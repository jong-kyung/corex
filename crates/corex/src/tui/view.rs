//! Draws the review: a top bar, the file sidebar, the diff, and a key hint line.

use corex_core::hunks::{DiffLine, LineKind};
use corex_core::repo::{FileStatus, SectionKind};
use corex_core::summary::LineCount;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};
use unicode_width::UnicodeWidthChar;

use super::app::{App, Focus};
use super::rows::{DiffStyle, Row};
use super::tree::Entry;

const SIDEBAR_WIDTH: u16 = 34;
const ADDED: Color = Color::Green;
const DELETED: Color = Color::Red;
const ADDED_BACKGROUND: Color = Color::Indexed(22);
const DELETED_BACKGROUND: Color = Color::Indexed(52);

pub fn draw(frame: &mut Frame, app: &mut App) {
    let [top, body, bottom] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(1),
    ])
    .areas(frame.area());
    let sidebar_width = SIDEBAR_WIDTH.min(body.width / 3);
    let [sidebar, diff] =
        Layout::horizontal([Constraint::Length(sidebar_width), Constraint::Fill(1)]).areas(body);

    draw_top_bar(frame, app, top);
    draw_sidebar(frame, app, sidebar);
    app.diff_area = diff;
    app.scroll = app.scroll.min(
        app.rows
            .rows
            .len()
            .saturating_sub(usize::from(diff.height).max(1)),
    );
    draw_diff(frame, app, diff);
    draw_hints(frame, app, bottom);
    if app.show_help {
        draw_help(frame);
    }
}

fn draw_top_bar(frame: &mut Frame, app: &App, area: Rect) {
    let root = app.state.root.to_string_lossy();
    let home = std::env::var("HOME").unwrap_or_default();
    let root = match root.strip_prefix(&home) {
        Some(rest) if !home.is_empty() => format!("~{rest}"),
        _ => root.into_owned(),
    };
    let style = match app.style {
        DiffStyle::Split => "split",
        DiffStyle::Unified => "unified",
    };
    let left = format!(" {root}  ·  {}", app.label);
    let line = Line::from(vec![
        Span::raw(fit(&left, area.width.saturating_sub(10) as usize)),
        Span::raw(style).dim(),
    ]);
    frame.render_widget(Paragraph::new(line).reversed(), area);
}

fn draw_sidebar(frame: &mut Frame, app: &mut App, area: Rect) {
    let block = Block::new()
        .borders(Borders::RIGHT)
        .border_style(Style::new().dim());
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let [list, totals] =
        Layout::vertical([Constraint::Fill(1), Constraint::Length(5)]).areas(inner);
    app.files_area = list;

    // Bring the selected file into view after it changes.
    let height = usize::from(list.height).max(1);
    let selected_entry = app
        .tree
        .iter()
        .position(|entry| matches!(entry, Entry::File { index, .. } if *index == app.selected));
    if let Some(entry) = selected_entry
        && app.reveal_selection
    {
        app.tree_scroll = app
            .tree_scroll
            .clamp(entry.saturating_sub(height - 1), entry);
    }
    app.reveal_selection = false;
    app.tree_scroll = app.tree_scroll.min(app.tree.len().saturating_sub(height));

    let width = usize::from(list.width);
    let lines: Vec<Line> = app
        .tree
        .iter()
        .skip(app.tree_scroll)
        .take(height)
        .map(|entry| match entry {
            Entry::Directory { name, depth } => {
                Line::from(fit(&format!("{}{name}", "  ".repeat(*depth)), width)).dim()
            }
            Entry::File { index, name, depth } => {
                let file = &app.state.files[*index];
                let count = counts(app.counts[*index]);
                let label = format!(
                    "{}{} {name}",
                    "  ".repeat(*depth),
                    status_letter(file.status)
                );
                let room = width.saturating_sub(count.width() + 1);
                let mut line = Line::from(vec![Span::raw(fit(&label, room)), Span::raw(" ")]);
                line.spans.extend(count.spans);
                match (*index == app.selected, app.focus) {
                    (true, Focus::Files) => line.reversed(),
                    (true, Focus::Diff) => line.bold(),
                    _ => line,
                }
            }
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), list);

    let names = ["Prod", "Tests", "Other", "Total"];
    let mut summary = vec![Line::from("")];
    for (name, count) in names.iter().zip(app.totals) {
        let mut line = Line::from(format!("{name:<6}")).dim();
        line.spans.extend(counts(count).spans);
        summary.push(line);
    }
    frame.render_widget(Paragraph::new(summary), totals);
}

fn draw_diff(frame: &mut Frame, app: &App, area: Rect) {
    if app.state.files.is_empty() {
        frame.render_widget(Paragraph::new("  No changes to review.").dim(), area);
        return;
    }
    let width = usize::from(area.width);
    let number_width = app.rows.number_width;
    let lines: Vec<Line> = app.rows.rows[app.scroll..]
        .iter()
        .take(usize::from(area.height))
        .map(|row| match row {
            Row::File(index) => file_header(app, *index, width),
            Row::Section(kind) => {
                let label = match kind {
                    SectionKind::Commit => "Committed",
                    SectionKind::Staged => "Staged",
                    SectionKind::Unstaged => "Unstaged",
                };
                Line::from(format!("  {label}")).italic().dim()
            }
            Row::Gap(count) => {
                let unit = if *count == 1 { "line" } else { "lines" };
                Line::from(fit(&format!("  ⋯ {count} unmodified {unit}"), width)).dim()
            }
            Row::Line(line) => unified_line(line, number_width, width),
            Row::Pair(left, right) => {
                let half = width.saturating_sub(1) / 2;
                let mut spans = split_side(left.as_ref(), number_width, half, true);
                spans.push(Span::raw("│").dim());
                spans.extend(split_side(
                    right.as_ref(),
                    number_width,
                    width - half - 1,
                    false,
                ));
                Line::from(spans)
            }
            Row::Note(text) => Line::from(fit(&format!("  {text}"), width)).italic().dim(),
            Row::Spacer => Line::from(""),
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), area);
}

fn file_header(app: &App, index: usize, width: usize) -> Line<'static> {
    let file = &app.state.files[index];
    let mut title = format!("▾ {}", file.path);
    if let (Some(old_path), FileStatus::Renamed) = (&file.old_path, file.status) {
        title.push_str(&format!(" ← {old_path}"));
    }
    let count = counts(app.counts[index]);
    let room = width.saturating_sub(count.width() + 1);
    let mut line = Line::from(vec![Span::raw(fit(&title, room)).bold(), Span::raw(" ")]);
    line.spans.extend(count.spans);
    line.underlined()
}

fn sign_and_style(kind: LineKind) -> (char, Style) {
    match kind {
        LineKind::Added => ('+', Style::new().fg(ADDED).bg(ADDED_BACKGROUND)),
        LineKind::Deleted => ('-', Style::new().fg(DELETED).bg(DELETED_BACKGROUND)),
        LineKind::Context => (' ', Style::new()),
    }
}

fn number(value: Option<u32>, width: usize) -> String {
    value.map_or_else(|| " ".repeat(width), |value| format!("{value:>width$}"))
}

fn unified_line(line: &DiffLine, number_width: usize, width: usize) -> Line<'static> {
    let (sign, style) = sign_and_style(line.kind);
    let gutter = format!(
        "{} {} ",
        number(line.old, number_width),
        number(line.new, number_width)
    );
    let room = width.saturating_sub(gutter.len());
    Line::from(vec![
        Span::raw(gutter).dim(),
        Span::styled(fit(&format!("{sign}{}", sanitize(&line.text)), room), style),
    ])
}

/// One half of a split row. The old side shows old line numbers, the new side new ones.
fn split_side(
    line: Option<&DiffLine>,
    number_width: usize,
    width: usize,
    old: bool,
) -> Vec<Span<'static>> {
    let Some(line) = line else {
        return vec![Span::raw(" ".repeat(width))];
    };
    let (sign, style) = sign_and_style(line.kind);
    let gutter = format!(
        "{} ",
        number(if old { line.old } else { line.new }, number_width)
    );
    let room = width.saturating_sub(gutter.len());
    vec![
        Span::raw(gutter).dim(),
        Span::styled(fit(&format!("{sign}{}", sanitize(&line.text)), room), style),
    ]
}

fn counts(count: LineCount) -> Line<'static> {
    Line::from(vec![
        Span::raw(format!("+{}", count.added)).fg(ADDED),
        Span::raw(" "),
        Span::raw(format!("-{}", count.deleted)).fg(DELETED),
    ])
}

fn status_letter(status: FileStatus) -> Span<'static> {
    match status {
        FileStatus::Added => "A".fg(ADDED),
        FileStatus::Untracked => "U".fg(ADDED),
        FileStatus::Deleted => "D".fg(DELETED),
        FileStatus::Renamed => "R".fg(Color::Yellow),
        FileStatus::Conflicted => "!".fg(Color::Magenta),
        FileStatus::Modified => "M".fg(Color::Yellow),
    }
}

fn draw_hints(frame: &mut Frame, app: &App, area: Rect) {
    let hints = match app.focus {
        Focus::Diff => " j/k scroll  n/p file  ]/[ hunk  s split  Tab files  ? help  q quit",
        Focus::Files => " j/k select  Enter diff  s split  Tab diff  ? help  q quit",
    };
    frame.render_widget(
        Paragraph::new(fit(hints, usize::from(area.width))).dim(),
        area,
    );
}

const HELP: &[(&str, &str)] = &[
    ("j / k", "scroll down or up"),
    ("Ctrl-d / Ctrl-u", "scroll half a page"),
    ("g / G", "jump to the top or bottom"),
    ("n / p", "next or previous file"),
    ("] / [", "next or previous hunk"),
    ("s", "switch split and unified"),
    ("Tab", "move between files and diff"),
    ("Enter", "show the selected file"),
    ("q", "quit"),
];

fn draw_help(frame: &mut Frame) {
    let lines: Vec<Line> = HELP
        .iter()
        .map(|(keys, action)| {
            Line::from(vec![
                Span::raw(format!(" {keys:<16}")).bold(),
                Span::raw(*action),
            ])
        })
        .collect();
    let height = lines.len() as u16 + 2;
    let area = frame.area();
    let [_, middle, _] = Layout::vertical([
        Constraint::Fill(1),
        Constraint::Length(height),
        Constraint::Fill(1),
    ])
    .areas(area);
    let [_, popup, _] = Layout::horizontal([
        Constraint::Fill(1),
        Constraint::Length(48),
        Constraint::Fill(1),
    ])
    .areas(middle);
    frame.render_widget(Clear, popup);
    frame.render_widget(
        Paragraph::new(lines).block(Block::bordered().title(" Keys ")),
        popup,
    );
}

/// Replaces tabs and control characters so file content can't move the cursor or
/// send escape sequences to the terminal.
fn sanitize(text: &str) -> String {
    let text = text.strip_suffix('\r').unwrap_or(text);
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '\t' => out.push_str("    "),
            character if character.is_control() => out.push('·'),
            character => out.push(character),
        }
    }
    out
}

/// Cuts `text` to `width` terminal cells and pads it with spaces to exactly that width.
fn fit(text: &str, width: usize) -> String {
    let mut out = String::new();
    let mut used = 0;
    for character in text.chars() {
        let cells = character.width().unwrap_or(0);
        if used + cells > width {
            break;
        }
        out.push(character);
        used += cells;
    }
    out.extend(std::iter::repeat_n(' ', width - used));
    out
}
