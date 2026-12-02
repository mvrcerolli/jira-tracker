mod app;
mod cache;
mod config;
mod filter;
mod github;
mod jira;
mod ui;
mod view;

use crossterm::event::{self, Event, KeyEventKind, KeyboardEnhancementFlags, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

fn main() -> anyhow::Result<()> {
    let cfg = match config::load() {
        Ok(c) => c,
        Err(e) => fail(&e.to_string()),
    };
    let client = match jira::Client::new(cfg) {
        Ok(c) => c,
        Err(e) => fail(&e.to_string()),
    };
    let (tx, rx) = mpsc::channel();
    let mut app = app::App::new(client, tx.clone());

    let mut term = ratatui::init();
    let mut keys = precise_keys();
    let input = Input::spawn(tx);
    let res = (|| -> anyhow::Result<()> {
        term.draw(|f| ui::draw(f, &mut app))?;
        while !app.quit {
            // sleep until a key or a background result arrives; wake sooner while
            // something animates or waits on a short timer
            let wait = if app.animating() { Duration::from_millis(80) } else { Duration::from_secs(1) };
            let first = match rx.recv_timeout(wait) {
                Ok(m) => Some(m),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            };
            // handle everything already queued before drawing once, so held keys never lag
            for m in first.into_iter().chain(std::iter::from_fn(|| rx.try_recv().ok())) {
                match m {
                    app::Msg::Term(Event::Key(k)) if k.kind == KeyEventKind::Press => app.on_key(k),
                    app::Msg::Term(_) => {}
                    m => app.on_msg(m),
                }
                app.tick();
                if app.quit || app.edit_config {
                    break;
                }
            }
            if app.edit_config {
                app.edit_config = false;
                input.pause();
                plain_keys(keys);
                ratatui::restore();
                let msg = edit_config();
                term = ratatui::init();
                keys = precise_keys();
                input.resume();
                match config::load().and_then(jira::Client::new) {
                    Ok(c) => app.reload_config(c),
                    Err(e) => app.status = format!("Config error: {}", e.to_string().replace('\n', " ")),
                }
                if let Some(m) = msg {
                    app.status = m;
                }
            }
            app.tick();
            term.draw(|f| ui::draw(f, &mut app))?;
        }
        Ok(())
    })();
    plain_keys(keys);
    ratatui::restore();
    app.save_cache(true);
    if let Err(e) = res {
        fail(&format!("Error: {e}"));
    }
    Ok(())
}

/// Reads terminal events on its own thread and sends them with the background results, so
/// the main loop sleeps until either arrives. Paused while an editor owns the terminal.
struct Input {
    paused: Arc<AtomicBool>,
    parked: Arc<AtomicBool>,
}

impl Input {
    fn spawn(tx: mpsc::Sender<app::Msg>) -> Self {
        let (paused, parked) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
        let (p, k) = (paused.clone(), parked.clone());
        std::thread::spawn(move || {
            loop {
                if p.load(Ordering::SeqCst) {
                    k.store(true, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(10));
                    continue;
                }
                // a short poll so a pause takes effect quickly
                match event::poll(Duration::from_millis(50)) {
                    Ok(true) => {
                        if let Ok(e) = event::read()
                            && tx.send(app::Msg::Term(e)).is_err()
                        {
                            break;
                        }
                    }
                    Ok(false) => {}
                    Err(_) => std::thread::sleep(Duration::from_millis(50)),
                }
            }
        });
        Input { paused, parked }
    }

    /// Stop reading and wait until the reader is out of `poll`, so it can't take the editor's keys.
    fn pause(&self) {
        self.parked.store(false, Ordering::SeqCst);
        self.paused.store(true, Ordering::SeqCst);
        while !self.parked.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn resume(&self) {
        self.paused.store(false, Ordering::SeqCst);
    }
}

/// Open the config in $VISUAL/$EDITOR (or a default) and wait for it to close.
fn edit_config() -> Option<String> {
    let p = config::path();
    let ed = std::env::var("VISUAL").or_else(|_| std::env::var("EDITOR")).ok().filter(|s| !s.trim().is_empty());
    let ed = ed.unwrap_or_else(|| if cfg!(windows) { "notepad".into() } else { "nano".into() });
    let mut parts = ed.split_whitespace();
    let prog = parts.next()?;
    match std::process::Command::new(prog).args(parts).arg(&p).status() {
        Ok(_) => None,
        Err(e) => Some(format!("Could not run {prog}: {e} (set $EDITOR) — config: {}", p.display())),
    }
}

/// Ask the terminal to report keys like Ctrl+1 and Alt+[ unambiguously (kitty keyboard
/// protocol), when it can. Returns whether it was turned on.
fn precise_keys() -> bool {
    let on = crossterm::terminal::supports_keyboard_enhancement().unwrap_or(false);
    on && crossterm::execute!(std::io::stdout(), PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)).is_ok()
}

fn plain_keys(on: bool) {
    if on {
        let _ = crossterm::execute!(std::io::stdout(), PopKeyboardEnhancementFlags);
    }
}

/// Print an error and exit. On Windows, wait for Enter so a double-clicked
/// console window doesn't close before the message can be read.
fn fail(msg: &str) -> ! {
    eprintln!("{msg}");
    if cfg!(windows) {
        eprintln!("\nPress Enter to close…");
        let _ = std::io::stdin().read_line(&mut String::new());
    }
    std::process::exit(1);
}
