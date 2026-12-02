use crate::app::{App, Pane, PopKind, ViewPrompt};
use crate::filter::{Group, MY_WORK};
use crate::github::{Checks, Pr, Review, age};
use crate::jira::{Cat, Detail};
use crate::view::{Col, EditKind};
use ratatui::{
    Frame,
    layout::{Constraint, Flex, Layout, Margin, Rect},
    style::{Color, Modifier, Style, Stylize},
    text::{Line, Span},
    widgets::{
        Block, BorderType, Cell, Clear, HighlightSpacing, List, ListItem, ListState, Padding, Paragraph, Row, Scrollbar,
        ScrollbarOrientation, ScrollbarState, Table, TableState, Wrap,
    },
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

const ACCENT: Color = Color::Cyan;
const MARK: Color = Color::Magenta;
/// background of the PR that belongs to the selected issue
const LINKED: Color = Color::Rgb(30, 45, 60);
/// Surfaces, a step darker / lighter than a dark terminal's background: the sidebar and
/// the detail sit on SUNK, pane title bars on SUNK (RAISED for the pane with the keyboard).
const SUNK: Color = Color::Rgb(24, 24, 37);
const RAISED: Color = Color::Rgb(49, 50, 68);
/// narrowest useful issue list / detail pane
const LIST_MIN: u16 = 76;
const DETAIL_MIN: u16 = 46;
const PRS_MIN: u16 = 46;
const LABEL_W: usize = 18;

// ---------- styles ----------
fn dim() -> Style {
    Style::new().dark_gray()
}

/// Secondary text inside selectable rows: stays readable on the selection background.
fn faint() -> Style {
    Style::new().add_modifier(Modifier::DIM)
}

fn sep() -> Span<'static> {
    Span::styled(" · ", dim())
}

/// A pane's border; the focused one is accented.
fn pane(focused: bool) -> Block<'static> {
    Block::bordered().border_type(BorderType::Rounded).border_style(if focused { Style::new().fg(ACCENT) } else { dim() })
}

/// Border of a popup.
fn overlay(title: String) -> Block<'static> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(ACCENT))
        .title(Span::styled(title, Style::new().fg(ACCENT).bold()))
}

/// The name that opens a pane title.
fn head(name: impl Into<String>, focused: bool) -> Span<'static> {
    Span::styled(name.into(), Style::new().bold().fg(if focused { ACCENT } else { Color::Reset }))
}

fn plain(s: impl Into<String>) -> Span<'static> {
    Span::styled(s.into(), Style::new().fg(Color::Reset))
}

/// A pane title, padded off the border.
fn title(parts: Vec<Span<'static>>) -> Line<'static> {
    let mut v = vec![Span::raw(" ")];
    v.extend(parts);
    v.push(Span::raw(" "));
    Line::from(v)
}

/// Selected row: filled in the pane that has the keyboard, only bold elsewhere.
fn sel(active: bool) -> Style {
    // bright text over the fill: dim keys, labels and dates would vanish into it
    if active { Style::new().bg(Color::DarkGray).fg(Color::White).bold().remove_modifier(Modifier::DIM) } else { Style::new().bold() }
}

fn bar(active: bool) -> Span<'static> {
    Span::styled("▌", if active { Style::new().fg(ACCENT) } else { dim() })
}

fn cat_color(c: &Cat) -> Color {
    match c {
        Cat::Todo => Color::Gray,
        Cat::Doing => Color::Blue,
        Cat::Done => Color::Green,
    }
}

fn prio_color(p: &str) -> Color {
    match p.to_lowercase().as_str() {
        "highest" | "blocker" | "critical" => Color::Red,
        "high" | "major" => Color::LightRed,
        "medium" => Color::Yellow,
        "low" | "minor" => Color::Green,
        "lowest" | "trivial" => Color::DarkGray,
        _ => Color::Gray,
    }
}

// ---------- text ----------
/// Cut `s` to `max` cells, ending in "…" when it was cut.
fn fit(s: &str, max: usize) -> String {
    if s.width() <= max {
        return s.to_string();
    }
    let mut out = String::new();
    let mut used = 0;
    for c in s.chars() {
        let w = c.width().unwrap_or(0);
        if used + w + 1 > max {
            break;
        }
        out.push(c);
        used += w;
    }
    if max > 0 {
        out.push('…');
    }
    out
}

/// The longest prefix of `s` that fits in `max` cells (at least one char), and the rest.
fn split_at_width(s: &str, max: usize) -> (&str, &str) {
    let mut used = 0;
    for (i, c) in s.char_indices() {
        let w = c.width().unwrap_or(0);
        if used + w > max && i > 0 {
            return s.split_at(i);
        }
        used += w;
    }
    (s, "")
}

/// Word-wrap one line to `width` cells. Continuation lines keep the line's indent;
/// words longer than a line (URLs) are split.
fn wrap(s: &str, width: usize) -> Vec<String> {
    let width = width.max(8);
    let lead = s.chars().take_while(|c| c.is_whitespace()).count();
    let indent = " ".repeat(if lead * 2 > width { 0 } else { lead });
    let mut out = vec![];
    let mut cur = indent.clone();
    let mut used = indent.len();
    let mut empty = true;
    for mut word in s.split_whitespace() {
        loop {
            let gap = usize::from(!empty);
            if used + gap + word.width() <= width {
                if !empty {
                    cur.push(' ');
                }
                cur.push_str(word);
                used += gap + word.width();
                empty = false;
                break;
            }
            // a word no line can hold (a path, a URL) fills what is left of this one
            let room = width.saturating_sub(used + gap);
            if empty || (word.width() > width - indent.len() && room >= 8) {
                let (head, tail) = split_at_width(word, room);
                if !empty {
                    cur.push(' ');
                }
                cur.push_str(head);
                word = tail;
            }
            out.push(std::mem::replace(&mut cur, indent.clone()));
            used = indent.len();
            empty = true;
            if word.is_empty() {
                break;
            }
        }
    }
    if !empty {
        out.push(cur);
    } else if out.is_empty() {
        out.push(String::new());
    }
    out
}

fn wrapped(text: &str, width: usize) -> impl Iterator<Item = Line<'static>> + '_ {
    text.lines().flat_map(move |l| wrap(l, width)).map(Line::raw)
}

/// Body text: wrapped, with Markdown headings ("## Title") shown as bold lines.
fn prose(text: &str, width: usize) -> Vec<Line<'static>> {
    let mut out = vec![];
    for l in text.lines() {
        let t = l.trim_start();
        let title = t.trim_start_matches('#');
        if t.len() - title.len() > 0 && title.starts_with(' ') {
            out.extend(wrap(title.trim(), width).into_iter().map(|s| Line::from(Span::styled(s, Style::new().bold()))));
        } else {
            out.extend(wrap(l, width).into_iter().map(Line::raw));
        }
    }
    out
}

/// Short facts in a row, " · " between them, continued on the next line when they don't fit.
fn flow(parts: Vec<Span<'static>>, width: usize) -> Vec<Line<'static>> {
    let mut lines: Vec<Vec<Span>> = vec![vec![]];
    let mut used = 0;
    for p in parts.into_iter().filter(|p| !p.content.is_empty()) {
        let p = Span::styled(fit(&p.content, width), p.style);
        let w = p.content.width();
        if used > 0 && used + 3 + w > width {
            lines.push(vec![]);
            used = 0;
        }
        let line = lines.last_mut().unwrap();
        if used > 0 {
            line.push(sep());
            used += 3;
        }
        line.push(p);
        used += w;
    }
    lines.into_iter().filter(|l| !l.is_empty()).map(Line::from).collect()
}

/// "── Title ────────" across `width`.
fn rule(t: &str, width: usize) -> Line<'static> {
    let head = format!("── {t} ");
    let fill = "─".repeat(width.saturating_sub(head.width()));
    Line::from(vec![Span::styled(head, dim()), Span::styled(fill, dim())])
}

fn section(t: &str) -> Line<'static> {
    Line::from(Span::styled(format!("── {t} "), Style::new().fg(ACCENT).bold()))
}

/// A thumb on the right border of `area` when `total` rows don't fit in `viewport`.
fn scrollbar(f: &mut Frame, area: Rect, total: usize, viewport: usize, offset: usize, focused: bool) {
    if viewport == 0 || total <= viewport {
        return;
    }
    let mut st = ScrollbarState::new(total - viewport + 1).position(offset).viewport_content_length(viewport);
    let sb = Scrollbar::new(ScrollbarOrientation::VerticalRight)
        .begin_symbol(None)
        .end_symbol(None)
        .track_symbol(None)
        .thumb_symbol("┃")
        .thumb_style(if focused { Style::new().fg(ACCENT) } else { dim() });
    f.render_stateful_widget(sb, area, &mut st);
}

/// The rows of a bordered pane, below `skip` header rows.
fn body(area: Rect, skip: u16) -> Rect {
    Rect { y: area.y + 1 + skip, height: area.height.saturating_sub(2 + skip), ..area }
}

/// A one-line note near the top of an empty list (`area`: the pane's content).
fn empty_note(f: &mut Frame, area: Rect, msg: &str) {
    if area.height == 0 {
        return;
    }
    let r = Rect { x: area.x + 2, width: area.width.saturating_sub(4), y: area.y + (area.height - 1).min(1), height: 1 };
    f.render_widget(Paragraph::new(Line::from(Span::styled(msg.to_string(), dim()))), r);
}

/// A main pane has no box around it: a title bar, a blank row, then the content, whose
/// area is returned. Its last column is kept for the scroll thumb.
/// Shown at the right of a title bar while the pane loads; turns while the loop wakes every 80 ms.
fn spinner() -> Span<'static> {
    const FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
    let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    Span::styled(FRAMES[(ms / 80 % 10) as usize], Style::new().fg(Color::Yellow))
}

/// `pos` with a spinner in front while loading.
fn busy_right(loading: bool, mut pos: Vec<Span<'static>>) -> Vec<Span<'static>> {
    if loading {
        if !pos.is_empty() {
            pos.insert(0, Span::raw(" "));
        }
        pos.insert(0, spinner());
    }
    pos
}

fn frame(f: &mut Frame, area: Rect, focused: bool, left: Vec<Span<'static>>, right: Vec<Span<'static>>) -> Rect {
    if area.height == 0 {
        return area;
    }
    let bar = Rect { height: 1, ..area };
    f.render_widget(Block::new().style(Style::new().bg(if focused { RAISED } else { SUNK })), bar);
    if focused {
        f.render_widget(Paragraph::new(Span::styled("▎", Style::new().fg(ACCENT))), bar);
    }
    let row = Rect { x: area.x + 1, width: area.width.saturating_sub(2), height: 1, ..area };
    let rw = right.iter().map(|s| s.content.width()).sum::<usize>() as u16;
    let [l, r] = Layout::horizontal([Constraint::Min(0), Constraint::Length(rw.min(row.width / 2))]).spacing(1).areas(row);
    f.render_widget(Paragraph::new(Line::from(left)), l);
    f.render_widget(Paragraph::new(Line::from(right).right_aligned()), r);
    let skip = if area.height >= 6 { 2 } else { 1 };
    Rect { y: area.y + skip, height: area.height.saturating_sub(skip), ..area }
}

/// `area` without its last column (the scroll thumb's).
fn rows_of(area: Rect) -> Rect {
    Rect { width: area.width.saturating_sub(1), ..area }
}

// ---------- layout ----------
struct Plan {
    side: Option<Rect>,
    /// sidebar shows keys only
    compact: bool,
    issues: Option<Rect>,
    prs: Option<Rect>,
    detail: Option<Rect>,
    /// the detail sits beside the lists (else under them)
    beside: bool,
}

/// Where each pane goes. Wide terminals put the detail beside the lists; narrower ones
/// first shrink the sidebar to project keys, then stack the detail under the lists.
fn plan(app: &App, main: Rect) -> Plan {
    let w = main.width;
    let sw = SideWidths::of(app);
    let both = LIST_MIN + DETAIL_MIN;
    let (side_w, compact, beside) = match (app.show_projects, app.show_detail) {
        (false, d) => (0, false, d && w >= both),
        (true, true) if w >= sw.full + both => (sw.full, false, true),
        (true, true) if w >= sw.compact + both => (sw.compact, true, true),
        (true, _) if w >= sw.full + LIST_MIN => (sw.full, false, false),
        (true, _) => (sw.compact.min(w / 3), true, false),
    };
    let (side, rest) = if app.show_projects {
        let [s, r] = Layout::horizontal([Constraint::Length(side_w), Constraint::Min(0)]).spacing(1).areas(main);
        (Some(s), r)
    } else {
        (None, main)
    };
    let (lists, detail) = if !app.show_detail {
        (rest, None)
    } else if beside {
        let dw = (rest.width * 2 / 5).clamp(DETAIL_MIN, 96);
        let [l, d] = Layout::horizontal([Constraint::Min(0), Constraint::Length(dw)]).spacing(1).areas(rest);
        (l, Some(d))
    } else {
        let dh = (rest.height * 9 / 20).max(6).min(rest.height.saturating_sub(4));
        let [l, d] = Layout::vertical([Constraint::Min(0), Constraint::Length(dh)]).spacing(1).areas(rest);
        (l, Some(d))
    };
    let (issues, prs) = if !app.show_prs() {
        (Some(lists), None)
    } else if lists.width >= LIST_MIN + PRS_MIN {
        // wide: the cards sit beside the issues
        let pw = (lists.width * 2 / 5).clamp(PRS_MIN, 60);
        let [a, b] = Layout::horizontal([Constraint::Min(0), Constraint::Length(pw)]).spacing(1).areas(lists);
        (Some(a), Some(b))
    } else if lists.height < 14 {
        // no room for two lists: keep the one being used
        if app.focus == Pane::Prs { (None, Some(lists)) } else { (Some(lists), None) }
    } else {
        // under the issues: two rows a card (plus the title), up to half
        let want = app.visible_prs().len().max(1) as u16 * 2 + 2;
        let h = want.min(lists.height / 2).max(4);
        let [a, b] = Layout::vertical([Constraint::Min(0), Constraint::Length(h)]).spacing(1).areas(lists);
        (Some(a), Some(b))
    };
    Plan { side, compact, issues, prs, detail, beside }
}

pub fn draw(f: &mut Frame, app: &mut App) {
    let gap = if f.area().height >= 12 { 1 } else { 0 };
    let [top, main, footer] =
        Layout::vertical([Constraint::Length(1), Constraint::Min(1), Constraint::Length(1)]).spacing(gap).areas(f.area());
    draw_views(f, app, top);
    let p = plan(app, main);
    if let Some(r) = p.side {
        draw_projects(f, app, r, p.compact);
    }
    if let Some(r) = p.issues {
        draw_issues(f, app, r, p.compact);
    }
    if let Some(r) = p.prs {
        draw_prs(f, app, r)
    }
    if let Some(r) = p.detail {
        if app.focus == Pane::Prs { draw_pr_detail(f, app, r, p.beside) } else { draw_detail(f, app, r, p.beside) }
    }
    draw_footer(f, app, footer);
    if app.popup.is_some() {
        draw_popup(f, app);
    }
    if app.fpanel.is_some() {
        draw_filter(f, app);
    }
    if app.order_edit.is_some() {
        draw_order_edit(f, app);
    }
    if app.view_prompt.is_some() {
        draw_view_prompt(f, app);
    }
    if app.show_help {
        draw_help(f);
    }
}

// ---------- views ----------
/// The saved views as tabs: the open one lit, the others quiet.
fn draw_views(f: &mut Frame, app: &App, area: Rect) {
    let mut spans = vec![Span::raw(" ")];
    for (i, t) in app.tabs.views.iter().enumerate() {
        let n = if i < 9 { format!("{} ", i + 1) } else { String::new() };
        if i == app.tabs.active {
            let on = Style::new().bg(RAISED);
            spans.extend([
                Span::styled(format!(" {n}"), on.fg(Color::Gray)),
                Span::styled(format!("{} ", t.name), on.fg(ACCENT).bold()),
            ]);
        } else {
            spans.extend([Span::styled(format!(" {n}"), dim()), Span::styled(format!("{} ", t.name), Style::new().fg(Color::Gray))]);
        }
        spans.push(Span::raw(" "));
    }
    let right = Line::from(vec![Span::styled("n", Style::new().fg(ACCENT).bold()), Span::styled(" new view ", dim())]);
    let rw = right.width() as u16;
    let [l, r] = Layout::horizontal([Constraint::Min(0), Constraint::Length(rw)]).areas(area);
    f.render_widget(Paragraph::new(Line::from(spans)), l);
    f.render_widget(Paragraph::new(right), r);
}

/// Naming a view, or confirming that one goes.
fn draw_view_prompt(f: &mut Frame, app: &App) {
    let Some(p) = &app.view_prompt else { return };
    let current = &app.tabs.views[app.tabs.active].name;
    let (title, body) = match p {
        ViewPrompt::New(s) => (" New view ".to_string(), vec![search_line(s, true), Line::from(" starts as a copy of the open view".dark_gray())]),
        ViewPrompt::Rename(s) => (format!(" Rename “{current}” "), vec![search_line(s, true)]),
        ViewPrompt::Delete => (
            " Delete view ".to_string(),
            vec![
                Line::from(vec![Span::raw("Delete “"), Span::styled(current.clone(), Style::new().bold()), Span::raw("” and its filters?")]),
                Line::raw(""),
                Line::from(vec![
                    Span::styled("y", Style::new().fg(Color::Red).bold()),
                    Span::styled(" delete · ", dim()),
                    Span::styled("any other key", Style::new().bold()),
                    Span::styled(" keeps it", dim()),
                ]),
            ],
        ),
    };
    let w = (body.iter().map(|l| l.width()).max().unwrap_or(0).max(title.width()) as u16 + 6).clamp(40, 70);
    let r = centered(f, w, body.len() as u16 + 2);
    let b = overlay(title).padding(Padding::horizontal(1));
    let inner = b.inner(r);
    f.render_widget(b, r);
    f.render_widget(Paragraph::new(body), inner);
}

// ---------- projects ----------
struct SideWidths {
    full: u16,
    compact: u16,
    key: usize,
}

impl SideWidths {
    fn of(app: &App) -> Self {
        let real = || app.projects.iter().filter(|p| p.key != MY_WORK);
        let key = real().map(|p| p.key.width()).max().unwrap_or(0).max(2);
        let name = real().map(|p| p.name.width()).max().unwrap_or(0);
        let count = app.projects.iter().map(|p| app.issues.get(&p.key).map_or(1, |v| v.len().to_string().len())).max().unwrap_or(1);
        // selection bar (1) + pin (2) + scroll thumb (1) + margin (1)
        let full = 5 + key + 1 + name + 1 + count;
        let compact = 5 + key.max("My work".len()) + 1 + count;
        Self { full: full.clamp(24, 32) as u16, compact: compact as u16, key }
    }
}

fn draw_projects(f: &mut Frame, app: &mut App, area: Rect, compact: bool) {
    // the sidebar never takes the keyboard (Alt+↑/↓, Alt+1…9 pick a project): it only shows
    // which project is open
    let width = area.width.saturating_sub(3) as usize;
    let keyw = SideWidths::of(app).key;
    let current = app.proj_state.selected();
    let items: Vec<ListItem> = app
        .projects
        .iter()
        .enumerate()
        .map(|(idx, p)| {
            // only the open project stands out
            let quiet = current != Some(idx);
            let count = match app.issues.get(&p.key) {
                Some(v) => v.len().to_string(),
                None if app.loading.contains_key(&p.key) => "…".into(),
                None => String::new(),
            };
            let my_work = p.key == MY_WORK;
            let pin = match app.pinned.iter().position(|k| *k == p.key) {
                _ if my_work => "◎ ".into(),
                Some(i) if i < 9 => format!("{} ", i + 1),
                Some(_) => "★ ".into(),
                None => "  ".to_string(),
            };
            // cells for key + name; the counts sit right-aligned after a gap
            let room = width.saturating_sub(2 + 1 + count.width());
            let (key, name) = if my_work {
                (String::new(), fit("My work", room))
            } else if compact {
                (fit(&p.key, room), String::new())
            } else {
                let k = fit(&format!("{:<keyw$} ", p.key), room);
                let n = fit(&p.name, room.saturating_sub(k.width()));
                (k, n)
            };
            let pad = room.saturating_sub(key.width() + name.width()) + 1;
            ListItem::new(Line::from(vec![
                Span::styled(pin, if quiet { Style::new().fg(Color::Yellow).add_modifier(Modifier::DIM) } else { Style::new().fg(if my_work { ACCENT } else { Color::Yellow }) }),
                Span::styled(key, if quiet { faint() } else { Style::new().bold() }),
                Span::styled(
                    name,
                    match (quiet, my_work) {
                        (true, _) => faint(),
                        (false, true) => Style::new().fg(ACCENT).bold(),
                        (false, false) => Style::new(),
                    },
                ),
                Span::raw(" ".repeat(pad)),
                Span::styled(count, faint()),
            ]))
        })
        .collect();
    let n = app.projects.len();
    let mut t = vec![head("Projects", false)];
    if !compact {
        t.push(Span::styled(format!(" {n}"), dim()));
    }
    // the sidebar sits on its own darker surface
    f.render_widget(Block::new().style(Style::new().bg(SUNK)), area);
    let content = frame(f, area, false, t, busy_right(app.loading_projects, vec![]));
    let list = List::new(items)
        .highlight_style(Style::new().bg(RAISED).bold())
        .highlight_symbol(Span::styled("▌", Style::new().fg(ACCENT)))
        .highlight_spacing(HighlightSpacing::Always);
    f.render_stateful_widget(list, rows_of(content), &mut app.proj_state);
    scrollbar(f, content, n, content.height as usize, app.proj_state.offset(), false);
}

// ---------- issues ----------
/// Columns that fit in `avail` cells, with their widths. Summary takes what is left; when it
/// would get too little, long columns narrow first, then the least important ones drop out.
fn fit_cols(cols: &[Col], nat: impl Fn(Col) -> usize, avail: usize) -> Vec<(Col, usize)> {
    let mut v: Vec<(Col, usize)> = cols.iter().map(|c| (*c, if *c == Col::Summary { 0 } else { nat(*c) })).collect();
    let want = if cols.contains(&Col::Summary) { (avail / 3).max(24) } else { 0 };
    // gutter (mark + selection bar) + one space before each column
    let total = |v: &[(Col, usize)]| 2 + v.len() + v.iter().map(|(_, w)| w).sum::<usize>() + want;
    for c in [Col::Assignee, Col::Reporter, Col::Labels] {
        if total(&v) <= avail {
            break;
        }
        if let Some(x) = v.iter_mut().find(|(k, _)| *k == c) {
            x.1 = x.1.min(10);
        }
    }
    for c in [Col::Reporter, Col::Type, Col::Labels, Col::Assignee, Col::Priority, Col::Pr, Col::Status] {
        if total(&v) <= avail {
            break;
        }
        v.retain(|(k, _)| *k != c);
    }
    let rest = avail.saturating_sub(total(&v) - want);
    if let Some(x) = v.iter_mut().find(|(k, _)| *k == Col::Summary) {
        x.1 = rest;
    }
    v
}

fn label_width(labels: &[&String]) -> usize {
    match labels {
        [] => 0,
        [one] => one.width(),
        [first, rest @ ..] => first.width() + 2 + rest.len().to_string().len(),
    }
}

/// Most important label, then "+N" for the rest; the label is cut so "+N" always shows.
fn label_cell(labels: &[&String], width: usize) -> Cell<'static> {
    let Some(first) = labels.first() else { return Cell::from("") };
    let more = if labels.len() > 1 { format!(" +{}", labels.len() - 1) } else { String::new() };
    let l = fit(first, width.saturating_sub(more.width()));
    Cell::from(Line::from(vec![Span::styled(l, faint()), Span::styled(more, faint())]))
}

fn draw_issues(f: &mut Frame, app: &mut App, area: Rect, named: bool) {
    let focused = app.focus == Pane::Issues;
    let sections = app.sections();
    let grouped = sections.iter().any(|s| !s.name.is_empty());
    // the plain list keeps its column names (the sort shows on one of them)
    let list = app.view.group_by() == crate::view::GroupBy::None;
    let show_pr = app.has_prs();
    let user_cols: Vec<Col> = app.view.shown_cols().into_iter().filter(|c| *c != Col::Pr || show_pr).collect();
    let by_issue = app.prs_by_issue();
    let pr_text = |key: &str| -> Option<(&Pr, String, String)> {
        let ps = by_issue.get(key)?;
        let more = if ps.len() > 1 { format!("+{}", ps.len() - 1) } else { String::new() };
        Some((ps[0], format!("#{}", ps[0].number), more))
    };
    // sized by every issue of the view, not only the searched ones, so columns don't jump while typing
    let all = app.current_project().and_then(|p| app.issues.get(&p.key)).map(|v| v.as_slice()).unwrap_or(&[]);
    let longest = all.iter().map(|i| i.summary.width()).max().unwrap_or(0);
    let nat = |c: Col| -> usize {
        let (content, cap) = match c {
            Col::Key => (all.iter().map(|i| i.key.width()).max(), 16),
            Col::Pr => (all.iter().filter_map(|i| pr_text(&i.key)).map(|(_, n, m)| n.len() + m.len()).max(), 10),
            Col::Status => (all.iter().map(|i| i.status.width()).max(), 14),
            Col::Priority => (all.iter().map(|i| i.priority.width()).max(), 8),
            Col::Assignee => (all.iter().map(|i| i.assignee.width()).max(), 16),
            Col::Reporter => (all.iter().map(|i| i.reporter.width()).max(), 16),
            Col::Type => (all.iter().map(|i| i.issuetype.width()).max(), 10),
            Col::Labels => (all.iter().map(|i| label_width(&app.view.sorted_labels(&i.labels))).max(), LABEL_W),
            Col::Summary => (None, 0),
        };
        let header = if list { c.name().width() + if c == app.sort_col { 2 } else { 0 } } else { 0 };
        content.unwrap_or(0).min(cap).max(header)
    };
    let cols = fit_cols(&user_cols, nat, area.width.saturating_sub(1) as usize);
    let issue_row = |i: &crate::jira::Issue| -> Row<'static> {
        let marked = app.marked.contains(&i.key);
        let mut cells = vec![Cell::from(if marked { "●" } else { " " }).fg(MARK)];
        cells.extend(cols.iter().map(|(c, w)| match c {
            Col::Key => {
                Cell::from(i.key.clone()).style(faint())
            }
            Col::Pr => match pr_text(&i.key) {
                Some((p, num, more)) => {
                    Cell::from(Line::from(vec![Span::styled(num, review_span(p).style), Span::styled(more, faint())]))
                }
                None => Cell::from(""),
            },
            Col::Status => Cell::from(fit(&i.status, *w)).fg(cat_color(&i.cat)),
            Col::Priority => Cell::from(fit(&i.priority, *w)).fg(prio_color(&i.priority)),
            Col::Assignee => person_cell(&i.assignee, *w),
            Col::Reporter => person_cell(&i.reporter, *w),
            Col::Type => Cell::from(fit(&i.issuetype, *w)).style(faint()),
            Col::Labels => label_cell(&app.view.sorted_labels(&i.labels), *w),
            Col::Summary => Cell::from(fit(&i.summary, *w)),
        }));
        let row = Row::new(cells);
        if marked { row.fg(MARK) } else { row }
    };

    // Table rows: group headers are blank rows here, written over after the table is drawn.
    let selected = app.issue_state.selected();
    let mut rows: Vec<Row> = vec![];
    let mut heads: Vec<(usize, Vec<Span<'static>>)> = vec![];
    let (mut item, mut sel_row, mut keep_top) = (0, None, 0);
    let (mut n, mut hidden) = (0, 0);
    for (si, s) in sections.iter().enumerate() {
        let mut head_row = None;
        if grouped {
            if si > 0 {
                rows.push(Row::new([""]));
            }
            let color = match s.cat {
                _ if s.folded => Color::DarkGray,
                Some(Cat::Doing) => Color::Blue,
                Some(Cat::Done) => Color::Green,
                _ => Color::Reset,
            };
            heads.push((
                rows.len(),
                vec![
                    Span::styled(if s.folded { "▸ " } else { "▾ " }, dim()),
                    Span::styled(s.name.clone(), Style::new().fg(color).bold()),
                    Span::styled(format!("  {} ", s.issues.len()), dim()),
                ],
            ));
            head_row = Some(rows.len());
            rows.push(Row::new([""]));
        }
        if s.folded {
            hidden += s.issues.len();
            if selected == Some(item) {
                (sel_row, keep_top) = (head_row, head_row.unwrap_or(0));
            }
            item += 1;
            continue;
        }
        for (k, i) in s.issues.iter().enumerate() {
            if selected == Some(item) {
                sel_row = Some(rows.len());
                // the first issue of a group brings its header along
                keep_top = if k == 0 { head_row.unwrap_or(rows.len()) } else { rows.len() };
            }
            rows.push(issue_row(i));
            item += 1;
        }
        n += s.issues.len();
    }
    let total_rows = rows.len();
    let (pkey, pname, loading) = match app.current_project() {
        Some(p) => (p.key.clone(), p.name.clone(), app.loading.contains_key(&p.key)),
        None => (String::new(), String::new(), false),
    };

    let my_work = pkey == MY_WORK;
    let mut t = vec![head(if my_work { "My work" } else { pkey.as_str() }, focused)];
    if (named || !app.show_projects) && !my_work && !pname.is_empty() {
        t.push(Span::styled(format!(" {pname}"), dim()));
    }
    t.push(Span::raw("  "));
    let more = if n + hidden >= crate::filter::MAX_ISSUES { "+" } else { "" };
    t.push(Span::styled(format!("{}{more}", n + hidden), dim()));
    let fdesc = app.filter_for(&pkey).short();
    if fdesc != "not done" {
        t.extend([sep(), Span::styled(format!("filter: {fdesc}"), Style::new().fg(Color::Yellow))]);
    }
    if hidden > 0 {
        t.extend([sep(), Span::styled(format!("{hidden} folded"), dim())]);
    }
    // there are no column names on screen: the sort is named when it isn't the usual one
    // (a sort on the grouped column changes nothing inside a group)
    let sort_shown = list || app.view.group_by().col() == Some(app.sort_col);
    if !sort_shown && !(app.sort_col == Col::Key && app.sort_desc) {
        let arrow = if app.sort_desc { "▼" } else { "▲" };
        t.extend([sep(), Span::styled(format!("by {} {arrow}", app.sort_col.name().to_lowercase()), dim())]);
    }
    if !app.filter.is_empty() || app.filtering {
        let cursor = if app.filtering { "▏" } else { "" };
        t.extend([sep(), Span::styled(format!("/{}{cursor}", app.filter), Style::new().fg(ACCENT).bold())]);
    }
    if !app.marked.is_empty() {
        t.extend([sep(), Span::styled(format!("● {} marked", app.marked.len()), Style::new().fg(MARK).bold())]);
    }
    if !loading && !app.fresh.contains(&pkey)
        && let Some(at) = app.fetched_at.get(&pkey)
    {
        t.extend([sep(), Span::styled(format!("cached {}", crate::cache::ago(*at)), dim())]);
    }
    let mut pos = vec![];
    if let Some(k) = app.current_issue_key()
        && let Some(i) = sections.iter().filter(|s| !s.folded).flat_map(|s| &s.issues).position(|i| i.key == k)
    {
        pos.push(Span::styled(format!("{}/{n}", i + 1), dim()));
    }
    let content = frame(f, area, focused, t, busy_right(loading || app.busy, pos));

    let widths: Vec<Constraint> = std::iter::once(Constraint::Length(1))
        .chain(cols.iter().map(|(c, w)| {
            // no wider than its longest text, so what follows the summary stays next to it
            Constraint::Length(if *c == Col::Summary { (*w).min(longest.max(24)) } else { *w } as u16)
        }))
        .collect();
    let empty = if total_rows > 0 {
        None
    } else if loading {
        Some("Loading…".to_string())
    } else if !app.filter.is_empty() {
        Some(format!("No issue matches “{}” — Esc clears the search", app.filter))
    } else {
        Some("No issues here — f changes the filter".to_string())
    };
    // the issue the detail pane shows stays filled while that pane has the keyboard
    let active = focused || app.focus == Pane::Detail;
    let mut table = Table::new(rows, widths)
        .row_highlight_style(sel(active))
        .highlight_symbol(bar(focused))
        .highlight_spacing(HighlightSpacing::Always)
        .column_spacing(1);
    if list {
        let arrow = if app.sort_desc { " ▼" } else { " ▲" };
        let names = std::iter::once(Cell::from("")).chain(cols.iter().map(|(c, _)| {
            if *c == app.sort_col {
                Cell::from(format!("{}{arrow}", c.name())).style(Style::new().fg(ACCENT).bold())
            } else {
                Cell::from(c.name()).style(Style::new().fg(Color::Gray).bold())
            }
        }));
        table = table.header(Row::new(names));
    }
    let view = (content.height as usize).saturating_sub(list as usize);
    // the table scrolls by rows (headers included); the app selects by issue.
    // Never scrolled past the end: folding a group pulls the rows above back in.
    let offset = app.issue_state.offset().min(keep_top).min(total_rows.saturating_sub(view));
    let mut state = TableState::new().with_offset(offset).with_selected(sel_row);
    let body = rows_of(content);
    f.render_stateful_widget(table, body, &mut state);
    *app.issue_state.offset_mut() = state.offset();
    let head_w = body.width.saturating_sub(2) as usize;
    for (row, mut spans) in heads {
        if row >= state.offset() && row < state.offset() + view {
            let y = content.y + (list as u16) + (row - state.offset()) as u16;
            if Some(row) == state.selected() && active {
                // on the selection fill: bright, like a selected issue
                spans = spans.into_iter().map(|s| s.style(Style::new().fg(Color::White).bold())).collect();
            }
            let used: usize = spans.iter().map(|s| s.content.width()).sum();
            spans.push(Span::styled("─".repeat(head_w.saturating_sub(used)), Style::new().fg(RAISED)));
            f.buffer_mut().set_line(body.x + 1, y, &Line::from(spans), head_w as u16);
        }
    }
    scrollbar(f, content, total_rows, view, state.offset(), focused);
    if let Some(msg) = empty {
        empty_note(f, content, &msg);
    }
}

fn person_cell(name: &str, width: usize) -> Cell<'static> {
    let c = Cell::from(fit(name, width));
    if name == "—" { c.style(faint()) } else { c }
}

// ---------- detail ----------
/// A pane of pre-wrapped lines, scrolled by `scroll` (clamped so the end stays on screen).
/// `title`: left and right parts of the title bar.
fn draw_scrolled(f: &mut Frame, area: Rect, title: (Vec<Span<'static>>, Vec<Span<'static>>), lines: Vec<Line<'static>>, scroll: &mut u16, focused: bool, beside: bool) {
    // beside the lists it sits on the sidebar's darker surface
    if beside {
        f.render_widget(Block::new().style(Style::new().bg(SUNK)), area);
    }
    let content = frame(f, area, focused, title.0, title.1);
    let view = content.height as usize;
    let total = lines.len();
    let max = total.saturating_sub(view);
    *scroll = (*scroll).min(max.min(u16::MAX as usize) as u16);
    let text = Rect { x: content.x + 1, width: content.width.saturating_sub(3), ..content };
    f.render_widget(Paragraph::new(lines).scroll((*scroll, 0)), text);
    scrollbar(f, content, total, view, *scroll as usize, focused);
}

/// The issue as a page: title, a few facts on one line, then the text. Dates and the reporter
/// stay in the background; the description starts as early as possible.
fn detail_lines(d: &Detail, cat: Option<&Cat>, width: usize) -> Vec<Line<'static>> {
    let bold = Style::new().bold();
    let day = |s: &str| s.get(..10).unwrap_or(s).to_string();
    let mut l: Vec<Line> = wrap(&d.summary, width).into_iter().map(|s| Line::from(Span::styled(s, bold))).collect();
    l.push(Line::raw(""));
    let who = if d.assignee == "—" { "Unassigned".to_string() } else { d.assignee.clone() };
    l.extend(flow(
        vec![
            Span::styled(d.status.clone(), Style::new().fg(cat.map_or(Color::Blue, cat_color)).bold()),
            Span::styled(d.priority.clone(), Style::new().fg(prio_color(&d.priority))),
            Span::raw(who),
        ],
        width,
    ));
    if !d.labels.is_empty() {
        l.extend(wrap(&d.labels.join(" · "), width).into_iter().map(|s| Line::from(Span::styled(s, Style::new().fg(Color::Yellow)))));
    }
    if let Some(p) = &d.parent {
        l.push(Line::from(vec![Span::styled("↳ ", dim()), Span::styled(fit(p, width.saturating_sub(2)), dim())]));
    }
    let mut dates = vec![format!("updated {}", day(&d.updated)), format!("created {}", day(&d.created))];
    if d.reporter != d.assignee {
        dates.push(format!("reported by {}", d.reporter));
    }
    l.extend(flow(dates.into_iter().map(|s| Span::styled(s, dim())).collect(), width));
    l.push(Line::raw(""));
    if d.description.trim().is_empty() {
        l.push(Line::from("No description".dark_gray().italic()));
    } else {
        l.extend(prose(&d.description, width));
    }
    if !d.comments.is_empty() {
        l.push(Line::raw(""));
        l.push(rule(&format!("Comments {}", d.comments.len()), width));
    }
    for (i, c) in d.comments.iter().enumerate() {
        if i > 0 {
            l.push(Line::raw(""));
        }
        l.push(Line::from(vec![Span::styled(c.author.clone(), bold), Span::styled(format!("  {}", c.created), dim())]));
        l.extend(wrapped(&c.body, width.saturating_sub(2)).map(|mut line| {
            line.spans.insert(0, Span::raw("  "));
            line
        }));
    }
    l
}

fn draw_detail(f: &mut Frame, app: &mut App, area: Rect, beside: bool) {
    let key = app.current_issue_key();
    let loading = key.as_ref().is_some_and(|k| app.detail_loading.contains(k));
    let focused = app.focus == Pane::Detail;
    let width = area.width.saturating_sub(4) as usize;
    let (t, lines) = match key.as_ref().and_then(|k| app.details.get(k)) {
        Some(d) => {
            let cat = app.issues.values().flatten().find(|i| i.key == d.key).map(|i| &i.cat);
            (vec![head(d.key.clone(), focused), sep(), plain(d.issuetype.clone())], detail_lines(d, cat, width))
        }
        None => {
            let msg = if key.is_some() { "Loading…" } else { "No issue selected" };
            (vec![head(key.unwrap_or_else(|| "Detail".into()), focused)], vec![Line::from(msg.dark_gray())])
        }
    };
    draw_scrolled(f, area, (t, busy_right(loading, vec![])), lines, &mut app.detail_scroll, focused, beside);
}

// ---------- footer ----------
type Hint = (&'static str, &'static str);

/// What the keys do right now. The last hint is always shown; the others as far as they fit.
fn hints(app: &App) -> Vec<Hint> {
    if app.show_help {
        return vec![("any key", "close")];
    }
    if app.popup.is_some() {
        return vec![("type", "search"), ("↑/↓", "choose"), ("Esc", "cancel"), ("Enter", "apply")];
    }
    if app.order_edit.is_some() {
        return vec![("j/k", "move"), ("J/K ←/→", "reorder"), ("Space", "show / hide"), ("Esc", "cancel"), ("Enter", "save")];
    }
    if app.fpanel.is_some() {
        return vec![
            ("↑/↓", "move"),
            ("←/→", "column"),
            ("Space", "tick"),
            ("type", "search"),
            ("Ctrl+x", "untick all"),
            ("Ctrl+r", "reset group"),
            ("Esc", "cancel"),
            ("Enter", "apply"),
        ];
    }
    if app.filtering {
        return vec![("type", "to search"), ("Esc", "clear"), ("Enter", "keep")];
    }
    match app.view_prompt {
        Some(ViewPrompt::Delete) => return vec![("y", "delete"), ("any other key", "keep")],
        Some(_) => return vec![("type", "a name"), ("Esc", "cancel"), ("Enter", "save")],
        None => {}
    }
    let mut h: Vec<Hint> = vec![];
    match app.focus {
        Pane::Issues if app.on_fold() => h.extend([("Enter", "unfold"), ("X", "unfold all")]),
        Pane::Issues => {
            // the few keys used all day; the rest is one `?` away
            if !app.filter.is_empty() {
                h.push(("Esc", "clear search"));
            } else if !app.marked.is_empty() {
                h.extend([("Esc", "unmark"), ("s", "status"), ("a", "assignee"), ("p", "priority")]);
                h.push(("?", "all keys"));
                return h;
            }
            h.extend([("Enter", "detail"), ("/", "search"), ("s", "status")]);
            if app.view.group_by() == crate::view::GroupBy::None {
                h.push(("t", "sort"));
            } else {
                h.push(("x", "fold group"));
            }
        }
        Pane::Prs => h.extend([("Enter", "detail"), ("o", "open"), ("Tab", "issues")]),
        Pane::Detail => h.extend([("j/k", "scroll"), ("o", "open"), ("Esc", "back")]),
    }
    h.push(("?", "all keys"));
    h
}

fn draw_footer(f: &mut Frame, app: &App, area: Rect) {
    // with the PR pane closed, only a review waiting for you is worth a mention
    let waiting = if app.show_prs() { 0 } else { app.visible_prs().iter().filter(|p| p.wants_me).count() };
    let note = if waiting > 0 { format!("● {waiting} PR waiting for you · g ") } else { String::new() };
    let ver = concat!("v", env!("CARGO_PKG_VERSION"), " ");
    let right_w = (note.width() + ver.len()) as u16;
    let [left, right] = Layout::horizontal([Constraint::Min(1), Constraint::Length(right_w)]).areas(area);
    let room = left.width.saturating_sub(1) as usize;
    let mut spans = vec![Span::raw(" ")];
    let mut used = 0;
    if !app.status.is_empty() {
        let color = if app.status.contains("rror") {
            Color::Red
        } else if app.busy {
            Color::Yellow
        } else {
            Color::Green
        };
        let s = fit(&app.status, room);
        used = s.width() + 2;
        spans.extend([Span::styled(s, Style::new().fg(color)), Span::raw("  ")]);
    }
    let all = hints(app);
    let cells = |(k, d): &Hint| k.width() + 1 + d.width();
    if let Some((last, rest)) = all.split_last() {
        let mut shown = vec![];
        used += cells(last);
        for h in rest {
            if used + cells(h) + 3 > room {
                break;
            }
            used += cells(h) + 3;
            shown.push(h);
        }
        shown.push(last);
        for (i, (k, d)) in shown.into_iter().enumerate() {
            if i > 0 {
                spans.push(sep());
            }
            spans.extend([Span::styled(*k, Style::new().fg(ACCENT).bold()), Span::styled(format!(" {d}"), Style::new().fg(Color::Gray))]);
        }
    }
    f.render_widget(Paragraph::new(Line::from(spans)), left);
    let tail = Line::from(vec![Span::styled(note, Style::new().fg(MARK)), Span::styled(ver, faint())]);
    f.render_widget(Paragraph::new(tail.right_aligned()), right);
}

// ---------- popups ----------
/// A `w` × `h` box in the middle of the screen, cleared.
fn centered(f: &mut Frame, w: u16, h: u16) -> Rect {
    let area = f.area();
    let [r] = Layout::horizontal([Constraint::Length(w.min(area.width))]).flex(Flex::Center).areas(area);
    let [r] = Layout::vertical([Constraint::Length(h.min(area.height))]).flex(Flex::Center).areas(r);
    f.render_widget(Clear, r);
    r
}

fn search_line(text: &str, cursor: bool) -> Line<'static> {
    Line::from(vec![Span::styled("› ", Style::new().fg(ACCENT)), Span::raw(format!("{text}{}", if cursor { "▏" } else { "" }))])
}

fn draw_popup(f: &mut Frame, app: &mut App) {
    let Some(p) = app.popup.as_mut() else { return };
    let what = match p.kind {
        PopKind::Status => "status",
        PopKind::Assignee => "assignee",
        PopKind::Priority => "priority",
        PopKind::Sort => "sort",
        PopKind::Group => "group",
    };
    let target = if p.targets.len() == 1 { p.targets[0].clone() } else { format!("{} issues", p.targets.len()) };
    let title = match p.kind {
        PopKind::Sort => " Sort by ".to_string(),
        PopKind::Group => " Group by ".to_string(),
        _ => format!(" Set {what} · {target} "),
    };

    // as big as the choices need (all of them, so typing doesn't resize it)
    let longest = p.opts.iter().map(|o| o.label.width()).max().unwrap_or(0).max(title.width());
    let w = (longest as u16 + 6).clamp(36, 64);
    let h = (p.opts.len() as u16 + 3).clamp(7, 22);
    let r = centered(f, w, h);
    let outer = overlay(title).padding(Padding::horizontal(1));
    let inner = outer.inner(r);
    f.render_widget(outer, r);

    let [search, list_area] = Layout::vertical([Constraint::Length(1), Constraint::Min(1)]).areas(inner);
    f.render_widget(Paragraph::new(search_line(&p.filter, true)), search);
    if p.loading {
        f.render_widget(Paragraph::new("Loading…".dark_gray()), list_area);
        return;
    }
    if let Some(e) = &p.error {
        f.render_widget(Paragraph::new(e.clone().red()).wrap(Wrap { trim: true }), list_area);
        return;
    }
    let items: Vec<ListItem> = p.visible().iter().map(|o| ListItem::new(o.label.clone())).collect();
    if items.is_empty() {
        f.render_widget(Paragraph::new("No match".dark_gray()), list_area);
        return;
    }
    let list = List::new(items).highlight_style(sel(true)).highlight_symbol(bar(true)).highlight_spacing(HighlightSpacing::Always);
    f.render_stateful_widget(list, list_area, &mut p.state);
}

fn draw_order_edit(f: &mut Frame, app: &mut App) {
    let Some(e) = app.order_edit.as_mut() else { return };
    let (title, hint) = match e.kind {
        EditKind::Columns => (" Columns ", " ✓ shown · top = leftmost "),
        EditKind::Labels => (" Label priority ", " top = shown first · ✗ never shown "),
    };
    let longest = e.items.iter().map(|(n, _)| n.width()).max().unwrap_or(0) as u16;
    let r = centered(f, (longest + 12).max(40), (e.items.len() as u16 + 2).clamp(5, 24));
    let b = overlay(title.to_string()).title_bottom(Line::from(hint.dark_gray()).right_aligned());
    let labels = e.kind == EditKind::Labels;
    let items: Vec<ListItem> = e
        .items
        .iter()
        .enumerate()
        .map(|(i, (n, shown))| {
            let (mark, st) = match (shown, labels) {
                (true, _) => ("✓", Style::new().fg(Color::Green)),
                (false, true) => ("✗", Style::new().fg(Color::Red)),
                (false, false) => (" ", Style::new()),
            };
            let name = if *shown { Style::new() } else { faint() };
            ListItem::new(Line::from(vec![
                Span::styled(format!("{:>3} ", i + 1), faint()),
                Span::styled(format!("{mark} "), st),
                Span::styled(n.clone(), name),
            ]))
        })
        .collect();
    let n = items.len();
    let list = List::new(items).block(b).highlight_style(sel(true)).highlight_symbol(bar(true)).highlight_spacing(HighlightSpacing::Always);
    f.render_stateful_widget(list, r, &mut e.state);
    scrollbar(f, body(r, 0), n, r.height.saturating_sub(2) as usize, e.state.offset(), true);
}

type HelpGroup = (&'static str, &'static [(&'static str, &'static str)]);

const HELP_LEFT: &[HelpGroup] = &[
    ("Navigate", &[
        ("j k  ↑ ↓", "up / down"),
        ("Home End", "top / bottom"),
        ("PgUp PgDn", "page"),
        ("Tab  ← →", "switch pane"),
        ("Alt+↑ ↓", "previous / next project"),
        ("Alt+1-9", "pinned project"),
    ]),
    ("Views", &[
        ("1-9", "open view"),
        ("Alt+[ ]", "previous / next view"),
        ("n  N", "new view (copy) / rename"),
        ("D", "delete view"),
    ]),
    ("Panels", &[
        ("Enter", "issue detail"),
        ("J K", "scroll detail"),
        ("z", "projects sidebar"),
        ("g", "pull requests"),
        ("o", "open issue / PR in browser"),
    ]),
    ("Find", &[
        ("/", "search text"),
        ("f", "filters (status, type, JQL…)"),
        ("t", "sort by column (again flips)"),
        ("v", "list, or group by status, project…"),
        ("x  X", "fold group / unfold all"),
        ("←  →", "previous / next group (list)"),
        ("Esc", "clear search, then marks"),
    ]),
];

const HELP_RIGHT: &[HelpGroup] = &[
    ("Edit", &[
        ("Space", "mark / unmark issue"),
        ("Ctrl+a", "mark / unmark all"),
        ("s", "status"),
        ("a", "assignee"),
        ("p", "priority"),
    ]),
    ("View", &[
        ("C", "columns: order / show"),
        ("L", "label priority"),
        ("e", "edit config (repos…)"),
    ]),
    ("Project", &[
        ("*", "pin / unpin"),
        ("r", "refresh project + PRs"),
        ("R", "reload everything"),
        ("Ctrl+c", "quit"),
    ]),
];

fn help_lines(groups: &[HelpGroup]) -> Vec<Line<'static>> {
    let mut lines = vec![];
    for (i, (group, keys)) in groups.iter().enumerate() {
        if i > 0 {
            lines.push(Line::raw(""));
        }
        lines.push(section(group));
        for (k, d) in *keys {
            lines.push(Line::from(vec![
                Span::styled(format!(" {k:<11}"), Style::new().fg(Color::Yellow)),
                Span::raw(*d),
            ]));
        }
        if *group == "Edit" {
            lines.push(Line::from(" acts on marked issues, else the selected one".dark_gray()));
        }
    }
    lines
}

fn legend_lines() -> Vec<Line<'static>> {
    let sym = |s: &'static str, c: Color, d: &'static str| {
        Line::from(vec![Span::styled(format!(" {s:<11}"), Style::new().fg(c)), Span::raw(d)])
    };
    vec![
        Line::raw(""),
        section("Legend"),
        sym("●", MARK, "marked"),
        sym("◎ My work", ACCENT, "assigned to you, all projects"),
        Line::from(vec![
            Span::styled(" #123       ", Style::new().fg(Color::Yellow)),
            Span::raw("PR: "),
            Span::styled("review", Style::new().fg(Color::Yellow)),
            Span::raw(" · "),
            Span::styled("approved", Style::new().fg(Color::Green)),
            Span::raw(" · "),
            Span::styled("changes", Style::new().fg(Color::Red)),
        ]),
    ]
}

fn draw_help(f: &mut Frame) {
    let left = help_lines(HELP_LEFT);
    let mut right = help_lines(HELP_RIGHT);
    right.extend(legend_lines());

    let two = f.area().width >= 100;
    let (w, h) = if two {
        (100, left.len().max(right.len()) as u16 + 2)
    } else {
        (50, (left.len() + right.len() + 1) as u16 + 2)
    };
    let r = centered(f, w, h);
    let b = overlay(concat!(" Keys · jt v", env!("CARGO_PKG_VERSION"), " ").to_string()).title_bottom(Line::from(" any key closes ".dark_gray()).right_aligned());
    let inner = b.inner(r).inner(Margin::new(1, 0));
    f.render_widget(b, r);
    if two {
        let [a, _, c] =
            Layout::horizontal([Constraint::Fill(1), Constraint::Length(3), Constraint::Fill(1)]).areas(inner);
        f.render_widget(Paragraph::new(left), a);
        f.render_widget(Paragraph::new(right), c);
    } else {
        let mut all = left;
        all.push(Line::raw(""));
        all.extend(right);
        f.render_widget(Paragraph::new(all), inner);
    }
}

fn draw_filter(f: &mut Frame, app: &mut App) {
    let Some(fp) = app.fpanel.as_mut() else { return };
    let opts = app.filter_opts.get(&fp.project);

    // tall enough for the longest group, so moving between groups doesn't resize it
    let most = opts.map_or(0, |o| o.groups.values().map(Vec::len).max().unwrap_or(0)) as u16;
    let area = f.area();
    let r = centered(f, (area.width * 4 / 5).clamp(40, 100), (most + 6).clamp(16, 30));
    let name = if fp.project == MY_WORK { "My work" } else { fp.project.as_str() };
    let outer = overlay(format!(" Filters · {name} "));
    let inner = outer.inner(r);
    f.render_widget(outer, r);
    let [left, right] = Layout::horizontal([Constraint::Length(34), Constraint::Min(10)]).areas(inner);

    // groups + summaries
    let gw = left.width.saturating_sub(5) as usize;
    let items: Vec<ListItem> = Group::ALL
        .iter()
        .map(|g| {
            let active = !fp.draft.is_group_default(*g);
            ListItem::new(vec![
                Line::from(Span::styled(g.name(), Style::new().bold())),
                Line::from(Span::styled(
                    format!("  {}", fit(&fp.draft.summary(*g), gw)),
                    if active { Style::new().fg(Color::Yellow) } else { faint() },
                )),
            ])
        })
        .collect();
    let mut gstate = ListState::default();
    gstate.select(Some(fp.group));
    let list = List::new(items)
        .block(pane(!fp.in_opts).title(title(vec![head("Group", !fp.in_opts)])))
        .highlight_style(sel(!fp.in_opts))
        .highlight_symbol(bar(!fp.in_opts))
        .highlight_spacing(HighlightSpacing::Always);
    f.render_stateful_widget(list, left, &mut gstate);

    let g = fp.current_group();
    let b = pane(fp.in_opts).title(title(vec![head(g.name(), fp.in_opts)]));
    if g == Group::Jql {
        let lines = vec![
            search_line(&fp.draft.jql, fp.in_opts),
            Line::raw(""),
            Line::from("Extra JQL, combined with the other groups using AND.".dark_gray()),
            Line::from("Examples:".dark_gray()),
            Line::from("  labels = backend".dark_gray()),
            Line::from("  created >= -30d".dark_gray()),
            Line::from("  text ~ \"login\"".dark_gray()),
            Line::from("Don't add ORDER BY.".dark_gray()),
        ];
        f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }).block(b), right);
        return;
    }

    let ri = b.inner(right);
    f.render_widget(b, right);
    let [search, list_area, hint] =
        Layout::vertical([Constraint::Length(1), Constraint::Min(1), Constraint::Length(1)]).areas(ri);
    f.render_widget(Paragraph::new(search_line(&fp.search, fp.in_opts)), search);
    let none_hint = match g {
        Group::Status => "Default: all except Done · none ticked = all",
        Group::Assignee => "None ticked = anyone",
        _ => "None ticked = any",
    };
    f.render_widget(Paragraph::new(none_hint.dark_gray()), hint);
    if opts.is_none() {
        f.render_widget(Paragraph::new("Loading…".dark_gray()), list_area);
        return;
    }
    let vis = fp.visible(opts);
    if fp.state.selected().is_none_or(|i| i >= vis.len()) {
        fp.state.select(if vis.is_empty() { None } else { Some(0) });
    }
    if vis.is_empty() {
        f.render_widget(Paragraph::new("No match".dark_gray()), list_area);
        return;
    }
    let items: Vec<ListItem> = vis
        .iter()
        .map(|c| {
            let on = fp.draft.is_ticked(g, &c.value, opts);
            ListItem::new(Line::from(vec![
                Span::styled(if on { "[x] " } else { "[ ] " }, if on { Style::new().fg(MARK) } else { faint() }),
                Span::styled(c.label.clone(), if on { Style::new().fg(MARK).bold() } else { Style::new() }),
            ]))
        })
        .collect();
    let n = items.len();
    let list = List::new(items)
        .highlight_style(if fp.in_opts { sel(true) } else { Style::new() })
        .highlight_symbol(bar(fp.in_opts))
        .highlight_spacing(HighlightSpacing::Always);
    f.render_stateful_widget(list, list_area, &mut fp.state);
    let track = Rect { x: right.x, width: right.width, ..list_area };
    scrollbar(f, track, n, list_area.height as usize, fp.state.offset(), fp.in_opts);
}

// ---------- GitHub pull requests ----------
fn review_span(p: &Pr) -> Span<'static> {
    if p.draft {
        return Span::styled("draft", faint());
    }
    match p.review {
        Review::Required | Review::None => Span::styled("review", Style::new().fg(Color::Yellow)),
        Review::Approved => Span::styled("approved", Style::new().fg(Color::Green)),
        Review::Changes => Span::styled("changes", Style::new().fg(Color::Red)),
    }
}

/// "4/5" colored by the rollup state; falls back to the symbol.
fn checks_count(p: &Pr) -> Span<'static> {
    if p.checks_total == 0 {
        return checks_span(p.checks);
    }
    let s = checks_span(p.checks);
    Span::styled(format!("{}/{}", p.checks_ok, p.checks_total), s.style)
}

fn checks_span(c: Checks) -> Span<'static> {
    match c {
        Checks::Pass => Span::styled("✓", Style::new().fg(Color::Green)),
        Checks::Fail => Span::styled("✗", Style::new().fg(Color::Red)),
        Checks::Pending => Span::styled("◌", Style::new().fg(Color::Yellow)),
        Checks::None => Span::styled("·", faint()),
    }
}

/// Second card background, so cards can touch without a gap between them.
const ZEBRA: Color = Color::Rgb(36, 37, 53);

/// What a PR is waiting on, in a word, and its color.
fn pr_state(p: &Pr) -> (&'static str, Color) {
    if p.draft {
        ("draft", Color::DarkGray)
    } else if p.wants_me {
        ("for you", MARK)
    } else {
        match p.review {
            Review::Changes => ("changes", Color::Red),
            Review::Approved => ("approved", Color::Green),
            _ => ("in review", Color::Yellow),
        }
    }
}

/// A two-line card per PR:
///   ▎ #436      feat(production): reserve purchases…   5d
///   ▎ TSM-251   in review  ·  ◌ 5/6             LorenzoM3
fn draw_prs(f: &mut Frame, app: &mut App, area: Rect) {
    let key = app.current_project().map(|p| p.key.clone()).unwrap_or_default();
    let focused = app.focus == Pane::Prs;
    let cur_issue = app.current_issue_key();
    let with_repo = app.repos_for(&key).len() > 1 || key == MY_WORK;
    let prs = app.visible_prs();
    let n = prs.len();
    let waiting = prs.iter().filter(|p| p.wants_me).count();
    let loading = app.prs_loading.contains(&key);
    let selected = app.pr_state.selected().filter(|i| *i < n);

    let mut t = vec![head("Pull requests", focused), Span::styled(format!("  {n}"), dim())];
    if waiting > 0 {
        t.extend([sep(), Span::styled(format!("● {waiting} waiting for you"), Style::new().fg(MARK).bold())]);
    }
    let mut pos = vec![];
    if let Some(i) = selected.filter(|_| focused) {
        pos.push(Span::styled(format!("{}/{n}", i + 1), dim()));
    }
    let content = frame(f, area, focused, t, busy_right(loading, pos));
    if let Some(e) = app.pr_errors.get(&key).filter(|_| n == 0) {
        let r = Rect { x: content.x + 2, width: content.width.saturating_sub(4), ..content };
        f.render_widget(Paragraph::new(Line::from(format!("GitHub: {e}").red())).wrap(Wrap { trim: true }), r);
        return;
    }
    if n == 0 {
        return empty_note(f, content, if loading { "Loading…" } else { "No open pull requests" });
    }

    // "M3System-TSM#492" → "TSM#492" when every repo starts the same way
    let short = |p: &Pr| p.repo.rsplit('/').next().unwrap_or("").to_string();
    let prefix = common_prefix(&app.prs.values().flatten().map(short).collect::<Vec<_>>());
    let num = |p: &Pr| if with_repo { format!("{}#{}", &short(p)[prefix..], p.number) } else { format!("#{}", p.number) };
    let pad = |s: &str, w: usize| {
        let s = fit(s, w);
        let gap = w.saturating_sub(s.width());
        s + &" ".repeat(gap)
    };
    let width = |v: &[Span]| v.iter().map(|s| s.content.width()).sum::<usize>();

    let w = content.width.saturating_sub(2) as usize;
    // PR number over its issue key, in a column of their own so every title starts at the same place
    let num_w = prs.iter().map(|p| num(p).width().max(p.issue.as_ref().map_or(0, |k| k.width()))).max().unwrap_or(3).clamp(3, 16);
    let gutter = 2 + num_w + 2;
    let mut lines: Vec<Line<'static>> = vec![];
    for (i, p) in prs.iter().enumerate() {
        let (state, color) = pr_state(p);
        let on = focused && selected == Some(i);
        let stripe = Span::styled(if on { "▌ " } else { "▎ " }, Style::new().fg(if on { ACCENT } else { color }));
        // 1: number │ title … age
        let right = age(&p.created_at);
        let title = fit(&p.title, w.saturating_sub(gutter + right.width() + 2));
        let gap = w.saturating_sub(gutter + title.width() + right.width());
        let l1 = vec![
            stripe.clone(),
            Span::styled(pad(&num(p), num_w + 2), Style::new().fg(ACCENT).bold()),
            Span::styled(title, if on { Style::new().bold() } else { Style::new() }),
            Span::raw(" ".repeat(gap)),
            Span::styled(right, faint()),
        ];
        // 2: issue │ state · checks … author
        let dot = || Span::styled("  ·  ", faint());
        let mut l2 = vec![
            stripe,
            Span::styled(pad(p.issue.as_deref().unwrap_or(""), num_w + 2), Style::new().fg(ACCENT).add_modifier(Modifier::DIM)),
            Span::styled(state, Style::new().fg(color)),
        ];
        if p.checks_total > 0 || p.checks != Checks::None {
            l2.extend([dot(), checks_span(p.checks)]);
            if p.checks_total > 0 {
                l2.push(Span::styled(format!(" {}/{}", p.checks_ok, p.checks_total), faint()));
            }
        }
        let used = width(&l2);
        let who = fit(&p.author, w.saturating_sub(used + 2));
        l2.push(Span::raw(" ".repeat(w.saturating_sub(used + who.width()))));
        l2.push(Span::styled(who, faint()));
        let bg = if on {
            RAISED
        } else if p.issue.is_some() && p.issue == cur_issue {
            LINKED
        } else if i % 2 == 0 {
            SUNK
        } else {
            ZEBRA
        };
        lines.push(Line::from(l1).bg(bg));
        lines.push(Line::from(l2).bg(bg));
    }
    // keep the selected card in view
    let view = content.height as usize;
    let sel_end = selected.map_or(0, |i| i * 2 + 2);
    let off = sel_end.saturating_sub(view).min(lines.len().saturating_sub(view));
    let area = Rect { x: content.x + 1, width: content.width.saturating_sub(1), ..content };
    let total = lines.len();
    f.render_widget(Paragraph::new(lines.into_iter().skip(off).take(view).collect::<Vec<_>>()), rows_of(area));
    scrollbar(f, area, total, view, off, focused);
}

/// Bytes shared by the start of every name, cut back to the last separator ("M3System-").
/// Zero when there is nothing to tell apart or nothing in common.
fn common_prefix(names: &[String]) -> usize {
    let Some(first) = names.first() else { return 0 };
    if names.iter().all(|n| n == first) {
        return 0;
    }
    let mut end = 0;
    for (i, c) in first.char_indices() {
        if !names.iter().all(|n| n[i..].starts_with(c)) {
            break;
        }
        if !c.is_alphanumeric() {
            end = i + c.len_utf8();
        }
    }
    end
}

fn draw_pr_detail(f: &mut Frame, app: &mut App, area: Rect, beside: bool) {
    let width = area.width.saturating_sub(4) as usize;
    let Some(p) = app.pr_state.selected().and_then(|i| app.visible_prs().get(i)).cloned() else {
        let l = vec![Line::from("No pull request selected".dark_gray())];
        draw_scrolled(f, area, (vec![head("Pull request", true)], vec![]), l, &mut app.detail_scroll, true, beside);
        return;
    };
    let bold = Style::new().bold();
    let mut l: Vec<Line> = wrap(&p.title, width).into_iter().map(|s| Line::from(Span::styled(s, bold))).collect();
    l.push(Line::raw(""));
    if p.wants_me {
        l.push(Line::from(Span::styled("● Your review is requested", Style::new().fg(MARK).bold())));
        l.push(Line::raw(""));
    }
    let review = review_span(&p);
    let state = match review.content.as_ref() {
        "review" => "waiting for review",
        "changes" => "changes requested",
        s => s,
    };
    let ci = checks_count(&p);
    l.extend(flow(
        vec![
            Span::styled(state.to_string(), review.style.bold()),
            Span::styled(format!("CI {}", ci.content), ci.style),
            Span::raw(p.author.clone()),
            Span::styled(format!("opened {} ago", age(&p.created_at)), dim()),
        ],
        width,
    ));
    l.extend(flow(
        vec![
            Span::styled(p.issue.clone().unwrap_or_default(), Style::new().fg(ACCENT)),
            Span::styled(format!("+{} -{} in {} files", p.additions, p.deletions, p.files), dim()),
        ],
        width,
    ));
    l.extend(wrap(&p.branch, width).into_iter().map(|s| Line::from(Span::styled(s, dim()))));
    l.push(Line::raw(""));
    if p.body.trim().is_empty() {
        l.push(Line::from("No description".dark_gray().italic()));
    } else {
        l.extend(prose(&p.body, width));
    }
    let t = vec![head(format!("{}#{}", p.repo.rsplit('/').next().unwrap_or(""), p.number), true), sep(), plain("pull request")];
    draw_scrolled(f, area, (t, vec![]), l, &mut app.detail_scroll, true, beside);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(l: &Line) -> String {
        l.spans.iter().map(|s| s.content.as_ref()).collect()
    }

    #[test]
    fn facts_flow_onto_the_next_line() {
        let parts = || vec![Span::raw("To Do"), Span::raw(""), Span::raw("Medium"), Span::raw("Ana Souza")];
        let wide: Vec<String> = flow(parts(), 40).iter().map(text).collect();
        assert_eq!(wide, ["To Do · Medium · Ana Souza"]);
        let narrow: Vec<String> = flow(parts(), 16).iter().map(text).collect();
        assert_eq!(narrow, ["To Do · Medium", "Ana Souza"]);
    }

    #[test]
    fn markdown_headings_lose_their_hashes() {
        let got: Vec<String> = prose("## What to build\nUse #1 first\n#hashtag", 40).iter().map(text).collect();
        assert_eq!(got, ["What to build", "Use #1 first", "#hashtag"]);
    }

    #[test]
    fn repo_names_lose_what_they_share() {
        let names = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let n = names(&["M3System-TSM", "M3System-T-Nax", "M3System-Tool-Services"]);
        assert_eq!(&n[0][common_prefix(&n)..], "TSM");
        assert_eq!(&n[1][common_prefix(&n)..], "T-Nax");
        // one repo, or nothing shared up to a separator: names stay whole
        assert_eq!(common_prefix(&names(&["api", "api"])), 0);
        assert_eq!(common_prefix(&names(&["webapp", "website"])), 0);
        assert_eq!(common_prefix(&[]), 0);
    }

    #[test]
    fn fit_cuts_with_ellipsis() {
        assert_eq!(fit("backend", 10), "backend");
        assert_eq!(fit("ready-for-agent", 8), "ready-f…");
        assert_eq!(fit("ação", 3), "aç…");
        assert_eq!(fit("abc", 0), "");
    }

    #[test]
    fn wrap_keeps_indent_and_splits_long_words() {
        assert_eq!(wrap("one two three", 8), ["one two", "three"]);
        assert_eq!(wrap("  - item one two", 10), ["  - item", "  one two"]);
        assert_eq!(wrap("abcdefghijkl", 8), ["abcdefgh", "ijkl"]);
        assert_eq!(wrap("- src/a/very/long/path.rs", 12), ["- src/a/very", "/long/path.r", "s"]);
        assert_eq!(wrap("", 8), [""]);
    }

    #[test]
    fn columns_narrow_then_drop_to_keep_the_summary() {
        let cols = [Col::Key, Col::Status, Col::Assignee, Col::Labels, Col::Summary, Col::Type];
        let nat = |c: Col| match c {
            Col::Key => 7,
            Col::Status => 11,
            Col::Assignee => 16,
            Col::Labels => 16,
            Col::Type => 9,
            _ => 7, // the header; Summary's own width is ignored
        };
        let names = |v: &[(Col, usize)]| v.iter().map(|(c, _)| *c).collect::<Vec<_>>();
        let width = |v: &[(Col, usize)], c: Col| v.iter().find(|(k, _)| *k == c).map(|(_, w)| *w);

        // roomy: every column at its natural width, Summary takes the rest
        let wide = fit_cols(&cols, nat, 160);
        assert_eq!(names(&wide), cols);
        assert_eq!(width(&wide, Col::Assignee), Some(16));
        assert_eq!(wide.iter().map(|(_, w)| w + 1).sum::<usize>() + 2, 160);

        // tighter: people and labels narrow before anything disappears
        let mid = fit_cols(&cols, nat, 96);
        assert_eq!(names(&mid), cols);
        assert_eq!(width(&mid, Col::Assignee), Some(10));

        // narrow: the least important columns go, Summary keeps a third of the width
        let narrow = fit_cols(&cols, nat, 60);
        assert_eq!(names(&narrow), [Col::Key, Col::Status, Col::Assignee, Col::Summary]);
        assert!(width(&narrow, Col::Summary).unwrap() >= 24);
    }
}
