//! Review state and input handling, kept apart from drawing so it can be tested.

use corex_core::repo::ReviewState;
use corex_core::summary::{Category, LineCount, category, line_count};
use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::{Position, Rect};

use super::rows::{self, DiffStyle, Rows};
use super::tree::{self, Entry};

/// Cells per sideways scroll step.
const PAN: isize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Diff,
    Files,
}

pub struct App {
    pub state: ReviewState,
    /// Describes what is under review, such as `Local changes`.
    pub label: String,
    pub style: DiffStyle,
    pub rows: Rows,
    pub tree: Vec<Entry>,
    pub counts: Vec<LineCount>,
    /// Prod, tests, other, and total line counts.
    pub totals: [LineCount; 4],
    /// The first diff row on screen.
    pub scroll: usize,
    /// How many cells the code is scrolled sideways.
    pub scroll_x: usize,
    /// The file highlighted in the sidebar.
    pub selected: usize,
    pub focus: Focus,
    pub show_help: bool,
    pub quit: bool,
    /// Where the last frame put the sidebar list and the diff, for scrolling and clicks.
    pub files_area: Rect,
    pub diff_area: Rect,
    /// The first tree entry on screen.
    pub tree_scroll: usize,
    /// Set when the selection changes, so the next frame scrolls the tree to it. Wheel
    /// scrolling leaves it alone so the tree can move away from the selection.
    pub reveal_selection: bool,
}

impl App {
    pub fn new(state: ReviewState, label: String, style: DiffStyle) -> Self {
        let counts: Vec<LineCount> = state.files.iter().map(line_count).collect();
        let mut totals = [LineCount::default(); 4];
        for (file, count) in state.files.iter().zip(&counts) {
            let slot = match category(&file.path) {
                Category::Prod => 0,
                Category::Tests => 1,
                Category::Other => 2,
            };
            totals[slot] += *count;
            totals[3] += *count;
        }
        Self {
            rows: rows::build(&state.files, style),
            tree: tree::build(&state.files),
            counts,
            totals,
            state,
            label,
            style,
            scroll: 0,
            scroll_x: 0,
            selected: 0,
            focus: Focus::Diff,
            show_help: false,
            quit: false,
            files_area: Rect::default(),
            diff_area: Rect::default(),
            tree_scroll: 0,
            reveal_selection: false,
        }
    }

    fn page(&self) -> usize {
        usize::from(self.diff_area.height).max(1)
    }

    fn max_scroll(&self) -> usize {
        self.rows.rows.len().saturating_sub(self.page())
    }

    fn scroll_to(&mut self, row: usize) {
        self.scroll = row.min(self.max_scroll());
        self.selected = self.file_at(self.scroll).unwrap_or(0);
    }

    fn scroll_by(&mut self, delta: isize) {
        self.scroll_to(self.scroll.saturating_add_signed(delta));
    }

    /// The file whose rows contain `row`.
    fn file_at(&self, row: usize) -> Option<usize> {
        self.rows
            .file_starts
            .partition_point(|&start| start <= row)
            .checked_sub(1)
    }

    fn select_file(&mut self, index: usize) {
        let Some(&start) = self.rows.file_starts.get(index) else {
            return;
        };
        self.scroll_to(start);
        // The last files may not reach the top of the screen, so keep the choice.
        self.selected = index;
        self.reveal_selection = true;
    }

    fn step_file(&mut self, forward: bool) {
        if self.state.files.is_empty() {
            return;
        }
        // The selection, not the top row, because the last files may not reach the top.
        let current = self.selected;
        let target = match forward {
            true => (current + 1).min(self.state.files.len() - 1),
            false if self.rows.file_starts[current] < self.scroll => current,
            false => current.saturating_sub(1),
        };
        self.select_file(target);
    }

    /// The cells left for code on one side, after the line numbers and the sign.
    fn code_width(&self) -> usize {
        let width = usize::from(self.diff_area.width);
        let numbers = self.rows.number_width;
        match self.style {
            DiffStyle::Unified => width.saturating_sub(2 * numbers + 3),
            DiffStyle::Split => (width.saturating_sub(1) / 2).saturating_sub(numbers + 2),
        }
    }

    /// The farthest sideways scroll, which puts the end of the longest line at the edge.
    pub fn max_scroll_x(&self) -> usize {
        self.rows.longest_line.saturating_sub(self.code_width())
    }

    fn pan(&mut self, delta: isize) {
        self.scroll_x = self
            .scroll_x
            .saturating_add_signed(delta)
            .min(self.max_scroll_x());
    }

    fn step_hunk(&mut self, forward: bool) {
        let starts = &self.rows.hunk_starts;
        let target = match forward {
            true => starts.iter().find(|&&start| start > self.scroll),
            false => starts.iter().rev().find(|&&start| start < self.scroll),
        };
        if let Some(&target) = target {
            self.scroll_to(target);
        }
    }

    pub fn set_style(&mut self, style: DiffStyle) {
        self.style = style;
        self.rows = rows::build(&self.state.files, style);
        self.select_file(self.selected);
    }

    pub fn handle_key(&mut self, key: KeyEvent) {
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        if self.show_help {
            self.show_help = false;
            return;
        }
        match key.code {
            KeyCode::Char('c') if control => self.quit = true,
            KeyCode::Char('q') => self.quit = true,
            KeyCode::Char('?') => self.show_help = true,
            KeyCode::Tab | KeyCode::BackTab => {
                self.focus = if self.focus == Focus::Diff {
                    Focus::Files
                } else {
                    Focus::Diff
                };
            }
            KeyCode::Char('s') => {
                self.set_style(if self.style == DiffStyle::Split {
                    DiffStyle::Unified
                } else {
                    DiffStyle::Split
                });
            }
            _ if self.focus == Focus::Files => self.handle_files_key(key),
            KeyCode::Char('d') if control => self.scroll_by((self.page() / 2) as isize),
            KeyCode::Char('u') if control => self.scroll_by(-((self.page() / 2) as isize)),
            KeyCode::PageDown => self.scroll_by(self.page() as isize),
            KeyCode::PageUp => self.scroll_by(-(self.page() as isize)),
            KeyCode::Char('j') | KeyCode::Down => self.scroll_by(1),
            KeyCode::Char('k') | KeyCode::Up => self.scroll_by(-1),
            KeyCode::Char('g') | KeyCode::Home => self.scroll_to(0),
            KeyCode::Char('G') | KeyCode::End => self.scroll_to(usize::MAX),
            KeyCode::Char('n') => self.step_file(true),
            KeyCode::Char('p') => self.step_file(false),
            KeyCode::Char('l') | KeyCode::Right => self.pan(PAN),
            KeyCode::Char('h') | KeyCode::Left => self.pan(-PAN),
            KeyCode::Char(']') => self.step_hunk(true),
            KeyCode::Char('[') => self.step_hunk(false),
            _ => {}
        }
    }

    fn handle_files_key(&mut self, key: KeyEvent) {
        let last = self.state.files.len().saturating_sub(1);
        match key.code {
            KeyCode::Char('j') | KeyCode::Down => self.select_file((self.selected + 1).min(last)),
            KeyCode::Char('k') | KeyCode::Up => self.select_file(self.selected.saturating_sub(1)),
            KeyCode::Char('g') | KeyCode::Home => self.select_file(0),
            KeyCode::Char('G') | KeyCode::End => self.select_file(last),
            KeyCode::Enter => self.focus = Focus::Diff,
            _ => {}
        }
    }

    pub fn handle_mouse(&mut self, mouse: MouseEvent) {
        let position = Position::new(mouse.column, mouse.row);
        let in_files = self.files_area.contains(position);
        match mouse.kind {
            MouseEventKind::ScrollDown if in_files => {
                self.tree_scroll = self.tree_scroll.saturating_add(3)
            }
            MouseEventKind::ScrollUp if in_files => {
                self.tree_scroll = self.tree_scroll.saturating_sub(3)
            }
            MouseEventKind::ScrollRight => self.pan(PAN),
            MouseEventKind::ScrollLeft => self.pan(-PAN),
            // Many terminals send Shift with the wheel for sideways scrolling.
            MouseEventKind::ScrollDown if mouse.modifiers.contains(KeyModifiers::SHIFT) => {
                self.pan(PAN)
            }
            MouseEventKind::ScrollUp if mouse.modifiers.contains(KeyModifiers::SHIFT) => {
                self.pan(-PAN)
            }
            MouseEventKind::ScrollDown => self.scroll_by(3),
            MouseEventKind::ScrollUp => self.scroll_by(-3),
            MouseEventKind::Down(MouseButton::Left) if in_files => {
                let entry = self.tree_scroll + usize::from(mouse.row - self.files_area.y);
                if let Some(Entry::File { index, .. }) = self.tree.get(entry) {
                    self.select_file(*index);
                    self.focus = Focus::Files;
                }
            }
            MouseEventKind::Down(MouseButton::Left) if self.diff_area.contains(position) => {
                self.focus = Focus::Diff;
            }
            _ => {}
        }
    }
}
