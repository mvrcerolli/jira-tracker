use crate::app::{App, Pane, PopKind};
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
        ScrollbarOrientation, ScrollbarState, Table, Wrap,
    },
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

const ACCENT: Color = Color::Cyan;
const MARK: Color = Color::Magenta;
const CHANGED: Color = Color::Yellow;
/// background of the PR that belongs to the selected issue
const LINKED: Color = Color::Rgb(30, 45, 60);
/// narrowest useful issue list / detail pane
const LIST_MIN: u16 = 76;
const DETAIL_MIN: u16 = 46;
const LABEL_W: usize = 16;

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
    if active { Style::new().bg(Color::DarkGray).bold() } else { Style::new().bold() }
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

/// "── Title ────────" across `width`.
fn rule(t: &str, width: usize) -> Line<'static> {
    let head = format!("── {t} ");
    let fill = "─".repeat(width.saturating_sub(head.width()));
    Line::from(vec![Span::styled(head, Style::new().fg(ACCENT).bold()), Span::styled(fill, dim())])
}

fn section(t: &str) -> Line<'static> {
    Line::from(Span::styled(format!("── {t} "), Style::new().fg(ACCENT).bold()))
}

/// Label/value pairs: two per line when there is room, else one.
fn fields(items: &[(&str, String, Style)], width: usize) -> Vec<Line<'static>> {
    const K: usize = 9;
    let cell = |(k, v, st): &(&str, String, Style), w: usize, pad: bool| -> Vec<Span<'static>> {
        let v = fit(v, w.saturating_sub(K));
        let fill = if pad { w.saturating_sub(K + v.width()) } else { 0 };
        vec![Span::styled(format!("{k:<9}"), dim()), Span::styled(v, *st), Span::raw(" ".repeat(fill))]
    };
    if width < 64 {
        return items.iter().map(|i| Line::from(cell(i, width, false))).collect();
    }
    let half = width / 2;
    items
        .chunks(2)
        .map(|pair| {
            let mut spans = cell(&pair[0], half - 1, true);
            if let Some(b) = pair.get(1) {
                spans.push(Span::raw(" "));
                spans.extend(cell(b, width - half, false));
            }
            Line::from(spans)
        })
        .collect()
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

/// A one-line note in the middle of an empty list.
fn empty_note(f: &mut Frame, area: Rect, msg: &str) {
    let b = body(area, 1).inner(Margin::new(2, 0));
    if b.height == 0 {
        return;
    }
    let r = Rect { y: b.y + (b.height - 1).min(1), height: 1, ..b };
    f.render_widget(Paragraph::new(Line::from(Span::styled(msg.to_string(), dim())).centered()), r);
}

// ---------- layout ----------
struct Plan {
    side: Option<Rect>,
    /// sidebar shows keys only
    compact: bool,
    issues: Option<Rect>,
    prs: Option<Rect>,
    detail: Option<Rect>,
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
    let [side, rest] = Layout::horizontal([Constraint::Length(side_w), Constraint::Min(0)]).areas(main);
    let (lists, detail) = if !app.show_detail {
        (rest, None)
    } else if beside {
        let dw = (rest.width * 2 / 5).clamp(DETAIL_MIN, 96);
        let [l, d] = Layout::horizontal([Constraint::Min(0), Constraint::Length(dw)]).areas(rest);
        (l, Some(d))
    } else {
        let dh = (rest.height * 9 / 20).max(6).min(rest.height.saturating_sub(4));
        let [l, d] = Layout::vertical([Constraint::Min(0), Constraint::Length(dh)]).areas(rest);
        (l, Some(d))
    };
    let (issues, prs) = if !app.show_prs() {
        (Some(lists), None)
    } else if lists.height < 14 {
        // no room for two lists: keep the one being used
        if app.focus == Pane::Prs { (None, Some(lists)) } else { (Some(lists), None) }
    } else {
        // the PR list takes the rows it needs, up to 2/5
        let want = app.visible_prs().len().max(1) as u16 + 3;
        let h = want.min(lists.height * 2 / 5).max(5);
        let [a, b] = Layout::vertical([Constraint::Min(0), Constraint::Length(h)]).areas(lists);
        (Some(a), Some(b))
    };
    Plan { side: app.show_projects.then_some(side), compact, issues, prs, detail }
}

pub fn draw(f: &mut Frame, app: &mut App) {
    let [main, footer] = Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(f.area());
    let p = plan(app, main);
    if let Some(r) = p.side {
        draw_projects(f, app, r, p.compact);
    }
    if let Some(r) = p.issues {
        draw_issues(f, app, r, p.compact || p.side.is_none());
    }
    if let Some(r) = p.prs {
        draw_prs(f, app, r);
    }
    if let Some(r) = p.detail {
        if app.focus == Pane::Prs { draw_pr_detail(f, app, r) } else { draw_detail(f, app, r) }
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
    if app.show_help {
        draw_help(f);
    }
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
        let changed = if app.projects.iter().any(|p| app.changed_count(&p.key) > 0) { 4 } else { 0 };
        // borders (2) + selection bar (1) + pin (2)
        let full = 5 + key + 1 + name + 1 + changed + count;
        let compact = 5 + key.max("My work".len()) + 1 + count;
        Self { full: full.clamp(24, 32) as u16, compact: compact as u16, key }
    }
}

fn draw_projects(f: &mut Frame, app: &mut App, area: Rect, compact: bool) {
    let focused = app.focus == Pane::Projects;
    let width = area.width.saturating_sub(3) as usize;
    let keyw = SideWidths::of(app).key;
    let items: Vec<ListItem> = app
        .projects
        .iter()
        .map(|p| {
            let count = match app.issues.get(&p.key) {
                Some(v) => v.len().to_string(),
                None if app.loading.contains_key(&p.key) => "…".into(),
                None => String::new(),
            };
            let n_changed = app.changed_count(&p.key);
            let changed = if n_changed > 0 && !compact { format!("+{n_changed} ") } else { String::new() };
            let my_work = p.key == MY_WORK;
            let pin = match app.pinned.iter().position(|k| *k == p.key) {
                _ if my_work => "◎ ".into(),
                Some(i) if i < 9 => format!("{} ", i + 1),
                Some(_) => "★ ".into(),
                None => "  ".to_string(),
            };
            // cells for key + name; the counts sit right-aligned after a gap
            let room = width.saturating_sub(2 + 1 + changed.width() + count.width());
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
            let count_style = if compact && n_changed > 0 { Style::new().fg(CHANGED).bold() } else { faint() };
            ListItem::new(Line::from(vec![
                Span::styled(pin, Style::new().fg(if my_work { ACCENT } else { Color::Yellow })),
                Span::styled(key, Style::new().bold()),
                Span::styled(name, if my_work { Style::new().fg(ACCENT).bold() } else { Style::new() }),
                Span::raw(" ".repeat(pad)),
                Span::styled(changed, Style::new().fg(CHANGED).bold()),
                Span::styled(count, count_style),
            ]))
        })
        .collect();
    let n = app.projects.len();
    let mut t = vec![head("Projects", focused)];
    if app.loading_projects {
        t.push(Span::styled(" loading…", Style::new().fg(Color::Yellow)));
    } else if !compact {
        t.push(Span::styled(format!(" {n}"), dim()));
    }
    let list = List::new(items)
        .block(pane(focused).title(title(t)))
        .highlight_style(sel(focused))
        .highlight_symbol(Span::styled("▌", Style::new().fg(ACCENT)))
        .highlight_spacing(HighlightSpacing::Always);
    f.render_stateful_widget(list, area, &mut app.proj_state);
    scrollbar(f, body(area, 0), n, area.height.saturating_sub(2) as usize, app.proj_state.offset(), focused);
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
    Cell::from(Line::from(vec![Span::styled(l, Style::new().fg(Color::Yellow)), Span::styled(more, faint())]))
}

fn draw_issues(f: &mut Frame, app: &mut App, area: Rect, named: bool) {
    let focused = app.focus == Pane::Issues;
    let baselined = app.current_project().is_some_and(|p| app.cache.baselined.contains(&p.key));
    let issues = app.visible_issues();
    let show_pr = app.has_prs();
    let user_cols: Vec<Col> = app.view.cols().into_iter().filter(|c| *c != Col::Pr || show_pr).collect();
    let by_issue = app.prs_by_issue();
    let pr_text = |key: &str| -> Option<(&Pr, String, String)> {
        let ps = by_issue.get(key)?;
        let more = if ps.len() > 1 { format!("+{}", ps.len() - 1) } else { String::new() };
        Some((ps[0], format!("#{}", ps[0].number), more))
    };
    let labels: Vec<Vec<&String>> = issues.iter().map(|i| app.view.sorted_labels(&i.labels)).collect();
    // sized by every issue of the view, not only the searched ones, so columns don't jump while typing
    let all = app.current_project().and_then(|p| app.issues.get(&p.key)).map(|v| v.as_slice()).unwrap_or(&[]);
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
        let header = c.name().width() + if c == app.sort_col { 2 } else { 0 };
        content.unwrap_or(0).min(cap).max(header)
    };
    let cols = fit_cols(&user_cols, nat, area.width.saturating_sub(2) as usize);
    let rows: Vec<Row> = issues
        .iter()
        .zip(&labels)
        .map(|(i, labels)| {
            let marked = app.marked.contains(&i.key);
            let changed = baselined && app.is_changed(i);
            let (sym, sym_color) = if marked {
                ("●", MARK)
            } else if changed {
                ("◆", CHANGED)
            } else {
                (" ", MARK)
            };
            let mut cells = vec![Cell::from(sym).fg(sym_color)];
            cells.extend(cols.iter().map(|(c, w)| match c {
                Col::Key => {
                    let k = Cell::from(i.key.clone()).bold();
                    if changed { k.fg(CHANGED) } else { k }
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
                Col::Labels => label_cell(labels, *w),
                Col::Summary => Cell::from(fit(&i.summary, *w)),
            }));
            let row = Row::new(cells);
            if marked { row.fg(MARK) } else { row }
        })
        .collect();
    let n = issues.len();
    let (pkey, pname, loading) = match app.current_project() {
        Some(p) => (p.key.clone(), p.name.clone(), app.loading.contains_key(&p.key)),
        None => (String::new(), String::new(), false),
    };

    let my_work = pkey == MY_WORK;
    let mut t = vec![head(if my_work { "My work" } else { pkey.as_str() }, focused)];
    if named && !my_work && !pname.is_empty() {
        t.push(Span::styled(format!(" {pname}"), dim()));
    }
    let more = if n >= crate::filter::MAX_ISSUES { "+" } else { "" };
    t.extend([sep(), plain(format!("{n}{more} issues")), sep()]);
    let fdesc = app.filter_for(&pkey).short();
    if fdesc == "not done" {
        t.push(Span::styled(fdesc, dim()));
    } else {
        t.push(Span::styled(format!("filter: {fdesc}"), Style::new().fg(Color::Yellow)));
    }
    if !app.filter.is_empty() || app.filtering {
        let cursor = if app.filtering { "▏" } else { "" };
        t.extend([sep(), Span::styled(format!("/{}{cursor}", app.filter), Style::new().fg(ACCENT).bold())]);
    }
    if loading {
        t.extend([sep(), Span::styled("loading…", Style::new().fg(Color::Yellow))]);
    } else if !app.fresh.contains(&pkey)
        && let Some(at) = app.fetched_at.get(&pkey)
    {
        t.extend([sep(), Span::styled(format!("cached {}", crate::cache::ago(*at)), dim())]);
    }
    let mut block = pane(focused).title(title(t));
    if !app.marked.is_empty() {
        let m = Span::styled(format!(" ● {} marked ", app.marked.len()), Style::new().fg(MARK).bold());
        block = block.title_bottom(Line::from(m));
    }
    if let Some(i) = app.issue_state.selected().filter(|_| n > 0) {
        block = block.title_bottom(Line::from(Span::styled(format!(" {}/{n} ", i + 1), dim())).right_aligned());
    }

    let arrow = if app.sort_desc { " ▼" } else { " ▲" };
    let header: Vec<String> = std::iter::once(String::new())
        .chain(cols.iter().map(|(c, _)| if *c == app.sort_col { format!("{}{arrow}", c.name()) } else { c.name().to_string() }))
        .collect();
    let widths: Vec<Constraint> = std::iter::once(Constraint::Length(1))
        .chain(cols.iter().map(|(c, w)| if *c == Col::Summary { Constraint::Fill(1) } else { Constraint::Length(*w as u16) }))
        .collect();
    let empty = if n > 0 {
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
    let table = Table::new(rows, widths)
        .header(Row::new(header).style(Style::new().fg(ACCENT).bold()))
        .block(block)
        .row_highlight_style(sel(active))
        .highlight_symbol(bar(focused))
        .highlight_spacing(HighlightSpacing::Always)
        .column_spacing(1);
    f.render_stateful_widget(table, area, &mut app.issue_state);
    scrollbar(f, body(area, 1), n, area.height.saturating_sub(3) as usize, app.issue_state.offset(), focused);
    if let Some(msg) = empty {
        empty_note(f, area, &msg);
    }
}

fn person_cell(name: &str, width: usize) -> Cell<'static> {
    let c = Cell::from(fit(name, width));
    if name == "—" { c.style(faint()) } else { c }
}

// ---------- detail ----------
/// A pane of pre-wrapped lines, scrolled by `scroll` (clamped so the end stays on screen).
fn draw_scrolled(f: &mut Frame, area: Rect, mut block: Block<'static>, lines: Vec<Line<'static>>, scroll: &mut u16, focused: bool) {
    let view = block.inner(area).height as usize;
    let total = lines.len();
    let max = total.saturating_sub(view);
    *scroll = (*scroll).min(max.min(u16::MAX as usize) as u16);
    if max > 0 {
        let hint = if focused { " j/k scroll " } else { " J/K scroll " };
        block = block.title_bottom(Line::from(Span::styled(hint, dim())).right_aligned());
    }
    f.render_widget(Paragraph::new(lines).scroll((*scroll, 0)).block(block), area);
    scrollbar(f, body(area, 0), total, view, *scroll as usize, focused);
}

fn detail_lines(d: &Detail, cat: Option<&Cat>, width: usize) -> Vec<Line<'static>> {
    let bold = Style::new().bold();
    let mut l: Vec<Line> = wrap(&d.summary, width).into_iter().map(|s| Line::from(Span::styled(s, bold))).collect();
    l.push(Line::raw(""));
    let mut items = vec![
        ("Status", d.status.clone(), Style::new().fg(cat.map_or(Color::Blue, cat_color)).bold()),
        ("Priority", d.priority.clone(), Style::new().fg(prio_color(&d.priority))),
        ("Assignee", d.assignee.clone(), Style::new()),
        ("Reporter", d.reporter.clone(), Style::new()),
        ("Created", d.created.clone(), Style::new()),
        ("Updated", d.updated.clone(), Style::new()),
    ];
    if let Some(p) = &d.parent {
        items.push(("Parent", p.clone(), Style::new()));
    }
    l.extend(fields(&items, width));
    if !d.labels.is_empty() {
        for (i, s) in wrap(&d.labels.join(", "), width.saturating_sub(9)).into_iter().enumerate() {
            l.push(Line::from(vec![
                Span::styled(format!("{:<9}", if i == 0 { "Labels" } else { "" }), dim()),
                Span::styled(s, Style::new().fg(Color::Yellow)),
            ]));
        }
    }
    l.push(Line::raw(""));
    l.push(rule("Description", width));
    if d.description.trim().is_empty() {
        l.push(Line::from("No description".dark_gray().italic()));
    } else {
        l.extend(wrapped(&d.description, width));
    }
    l.push(Line::raw(""));
    l.push(rule(&format!("Comments ({})", d.comments.len()), width));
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

fn detail_block(focused: bool, t: Vec<Span<'static>>) -> Block<'static> {
    pane(focused).title(title(t)).padding(Padding::horizontal(1))
}

fn draw_detail(f: &mut Frame, app: &mut App, area: Rect) {
    let key = app.current_issue_key();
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
    draw_scrolled(f, area, detail_block(focused, t), lines, &mut app.detail_scroll, focused);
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
    let mut h: Vec<Hint> = vec![];
    match app.focus {
        Pane::Projects => h.extend([("j/k", "move"), ("Enter", "issues"), ("*", "pin"), ("1-9", "jump"), ("r", "refresh"), ("z", "hide")]),
        Pane::Issues => {
            if !app.filter.is_empty() {
                h.push(("Esc", "clear search"));
            } else if !app.marked.is_empty() {
                h.push(("Esc", "unmark"));
            }
            h.extend([("Enter", "detail"), ("/", "search"), ("f", "filter"), ("t", "sort"), ("Space", "mark")]);
            h.extend([("s", "status"), ("a", "assignee"), ("p", "priority"), ("o", "open")]);
            if app.has_prs() {
                h.push(("g", "PRs"));
            }
        }
        Pane::Prs => h.extend([("j/k", "move"), ("Enter", "detail"), ("o", "open"), ("Tab", "issues"), ("g", "hide")]),
        Pane::Detail => h.extend([("j/k", "scroll"), ("Ctrl+d/u", "page"), ("o", "open"), ("h", "back"), ("Enter", "close")]),
    }
    h.push(("?", "help"));
    h
}

fn draw_footer(f: &mut Frame, app: &App, area: Rect) {
    let ver = concat!("v", env!("CARGO_PKG_VERSION"));
    let [left, right] = Layout::horizontal([Constraint::Min(1), Constraint::Length(ver.len() as u16 + 1)]).areas(area);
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
            spans.extend([Span::styled(*k, Style::new().bold()), Span::styled(format!(" {d}"), dim())]);
        }
    }
    f.render_widget(Paragraph::new(Line::from(spans)), left);
    f.render_widget(Paragraph::new(Line::from(ver.dark_gray()).right_aligned()), right);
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
    };
    let target = if p.targets.len() == 1 { p.targets[0].clone() } else { format!("{} issues", p.targets.len()) };
    let title = if p.kind == PopKind::Sort { " Sort by ".to_string() } else { format!(" Set {what} · {target} ") };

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
        ("Tab  h l", "switch pane"),
        ("1-9", "jump to pinned project"),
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
        ("c", "mark listed issues as seen"),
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
        sym("◆", CHANGED, "new / changed since last look"),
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
    let b = overlay(" Keys ".to_string()).title_bottom(Line::from(" any key closes ".dark_gray()).right_aligned());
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

fn draw_prs(f: &mut Frame, app: &mut App, area: Rect) {
    let key = app.current_project().map(|p| p.key.clone()).unwrap_or_default();
    let focused = app.focus == Pane::Prs;
    let cur_issue = app.current_issue_key();
    let repos = app.repos_for(&key);
    let with_repo = repos.len() > 1 || key == MY_WORK;
    let prs = app.visible_prs();
    let n = prs.len();
    let waiting = prs.iter().filter(|p| p.wants_me).count();
    let loading = app.prs_loading.contains(&key);

    let mut t = vec![head("Pull requests", focused), sep(), plain(format!("{n} open"))];
    if waiting > 0 {
        t.extend([sep(), Span::styled(format!("● {waiting} waiting for you"), Style::new().fg(MARK).bold())]);
    }
    if loading {
        t.extend([sep(), Span::styled("loading…", Style::new().fg(Color::Yellow))]);
    }
    let from = if key == MY_WORK { "my review / my PRs".to_string() } else { repos.join(", ") };
    t.extend([sep(), Span::styled(fit(&from, (area.width as usize / 3).max(12)), dim())]);
    let mut block = pane(focused).title(title(t));
    if let Some(e) = app.pr_errors.get(&key).filter(|_| n == 0) {
        let p = Paragraph::new(Line::from(format!("GitHub: {e}").red())).wrap(Wrap { trim: true }).block(block.padding(Padding::horizontal(1)));
        f.render_widget(p, area);
        return;
    }
    if let Some(i) = app.pr_state.selected().filter(|i| focused && *i < n) {
        block = block.title_bottom(Line::from(Span::styled(format!(" {}/{n} ", i + 1), dim())).right_aligned());
    }

    let num = |p: &Pr| {
        if with_repo { format!("{}#{}", p.repo.rsplit('/').next().unwrap_or(""), p.number) } else { format!("#{}", p.number) }
    };
    let ci = |p: &Pr| format!("{}/{}", p.checks_ok, p.checks_total).len();
    let num_w = prs.iter().map(|p| num(p).width()).max().unwrap_or(0).clamp(4, 26);
    let issue_w = prs.iter().filter_map(|p| p.issue.as_ref()).map(|k| k.width()).max().unwrap_or(0).clamp(5, 12);
    let ci_w = prs.iter().map(ci).max().unwrap_or(0).max(2);
    // the author gives way to the title in a narrow pane
    let inner = area.width.saturating_sub(2) as usize;
    let author_w = if inner < 72 { 0 } else { prs.iter().map(|p| p.author.width()).max().unwrap_or(0).clamp(6, 14) };
    let author = author_w > 0;
    // selection bar + the fixed columns, each with the space before it
    let fixed = 1 + 1 + [num_w, issue_w, 8, ci_w, 4].iter().map(|w| w + 1).sum::<usize>() + if author { author_w + 1 } else { 0 };
    let title_w = inner.saturating_sub(fixed + 1);
    let rows: Vec<Row> = prs
        .iter()
        .map(|p| {
            let linked = p.issue.is_some() && p.issue == cur_issue;
            let mut cells = vec![
                Cell::from(if p.wants_me { Span::styled("●", Style::new().fg(MARK).bold()) } else { Span::raw("") }),
                Cell::from(fit(&num(p), num_w)).bold(),
                match &p.issue {
                    Some(k) => Cell::from(fit(k, issue_w)).fg(ACCENT),
                    None => Cell::from("—").style(faint()),
                },
                Cell::from(fit(&p.title, title_w)),
            ];
            if author {
                cells.push(Cell::from(fit(&p.author, author_w)));
            }
            cells.extend([Cell::from(review_span(p)), Cell::from(checks_count(p)), Cell::from(age(&p.created_at)).style(faint())]);
            let row = Row::new(cells);
            if linked { row.bold().bg(LINKED) } else { row }
        })
        .collect();
    let len = |w: usize| Constraint::Length(w as u16);
    let mut header = vec!["", "#", "Issue", "Title"];
    let mut widths = vec![len(1), len(num_w), len(issue_w), Constraint::Fill(1)];
    if author {
        header.push("Author");
        widths.push(len(author_w));
    }
    header.extend(["Review", "CI", "Age"]);
    widths.extend([len(8), len(ci_w), len(4)]);
    let table = Table::new(rows, widths)
        .header(Row::new(header).style(Style::new().fg(ACCENT).bold()))
        .block(block)
        .row_highlight_style(if focused { sel(true) } else { Style::new() })
        .highlight_symbol(if focused { bar(true) } else { Span::raw(" ") })
        .highlight_spacing(HighlightSpacing::Always)
        .column_spacing(1);
    f.render_stateful_widget(table, area, &mut app.pr_state);
    scrollbar(f, body(area, 1), n, area.height.saturating_sub(3) as usize, app.pr_state.offset(), focused);
    if n == 0 {
        empty_note(f, area, if loading { "Loading…" } else { "No open pull requests" });
    }
}

fn draw_pr_detail(f: &mut Frame, app: &mut App, area: Rect) {
    let width = area.width.saturating_sub(4) as usize;
    let Some(p) = app.pr_state.selected().and_then(|i| app.visible_prs().get(i)).cloned() else {
        let b = detail_block(true, vec![head("Pull request", true)]);
        f.render_widget(Paragraph::new("No pull request selected".dark_gray()).block(b), area);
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
    l.extend(fields(
        &[
            ("Review", state.to_string(), review.style.bold()),
            ("CI", ci.content.to_string(), ci.style),
            ("Author", p.author.clone(), Style::new()),
            ("Opened", format!("{} ago", age(&p.created_at)), Style::new()),
            ("Issue", p.issue.clone().unwrap_or_else(|| "—".into()), Style::new().fg(ACCENT)),
            ("Changes", format!("+{} -{} in {} files", p.additions, p.deletions, p.files), Style::new()),
        ],
        width,
    ));
    for (i, s) in wrap(&p.branch, width.saturating_sub(9)).into_iter().enumerate() {
        l.push(Line::from(vec![Span::styled(format!("{:<9}", if i == 0 { "Branch" } else { "" }), dim()), Span::raw(s)]));
    }
    l.push(Line::raw(""));
    l.push(rule("Description", width));
    if p.body.trim().is_empty() {
        l.push(Line::from("No description".dark_gray().italic()));
    } else {
        l.extend(wrapped(&p.body, width));
    }
    let t = vec![head(format!("{}#{}", p.repo.rsplit('/').next().unwrap_or(""), p.number), true), sep(), plain("pull request")];
    draw_scrolled(f, area, detail_block(true, t), l, &mut app.detail_scroll, true);
}

#[cfg(test)]
mod tests {
    use super::*;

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
