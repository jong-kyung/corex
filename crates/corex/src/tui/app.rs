//! Review state and input handling, kept apart from drawing so it can be tested.

use corex_core::repo::ReviewState;
use corex_core::summary::{Category, LineCount, category, line_count};
use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::{Position, Rect};

use super::highlight::{Highlighter, Mode, Palette};
use super::keys::{Action, Keymap};
use super::rows::{self, Code, DiffStyle, Rows};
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
    pub keymap: Keymap,
    /// Describes what is under review, such as `Local changes`.
    pub label: String,
    pub style: DiffStyle,
    pub palette: Palette,
    /// Highlighted hunks, kept so switching styles doesn't highlight again.
    pub code: Code,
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
    /// The first help line on screen, for terminals too short to show all of it.
    pub help_scroll: usize,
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
    pub fn new(
        state: ReviewState,
        label: String,
        style: DiffStyle,
        keymap: Keymap,
        mode: Mode,
    ) -> Self {
        let code = rows::highlight(&state.files, &Highlighter::new(mode));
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
            rows: rows::build(&state.files, &code, style),
            code,
            palette: Palette::new(mode),
            tree: tree::build(&state.files),
            counts,
            totals,
            state,
            keymap,
            label,
            style,
            scroll: 0,
            scroll_x: 0,
            selected: 0,
            focus: Focus::Diff,
            show_help: false,
            help_scroll: 0,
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
        self.rows = rows::build(&self.state.files, &self.code, style);
        self.select_file(self.selected);
    }

    pub fn handle_key(&mut self, key: KeyEvent) {
        // Raw mode turns off the interrupt signal, so Ctrl-C always quits whatever the keymap says.
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            self.quit = true;
            return;
        }
        if self.show_help {
            // The scrolling keys move through a help too tall for the screen; others close it.
            match self.keymap.action(key) {
                Some(Action::ScrollDown) => self.help_scroll += 1,
                Some(Action::ScrollUp) => self.help_scroll = self.help_scroll.saturating_sub(1),
                _ => self.show_help = false,
            }
            return;
        }
        let Some(action) = self.keymap.action(key) else {
            return;
        };
        let half_page = (self.page() / 2) as isize;
        match action {
            Action::Quit => self.quit = true,
            Action::Help => {
                self.show_help = true;
                self.help_scroll = 0;
            }
            Action::ToggleFocus => {
                self.focus = if self.focus == Focus::Diff {
                    Focus::Files
                } else {
                    Focus::Diff
                };
            }
            Action::ToggleDiffStyle => {
                self.set_style(if self.style == DiffStyle::Split {
                    DiffStyle::Unified
                } else {
                    DiffStyle::Split
                });
            }
            _ if self.focus == Focus::Files => self.handle_files_action(action),
            Action::ScrollDown => self.scroll_by(1),
            Action::ScrollUp => self.scroll_by(-1),
            Action::ScrollLeft => self.pan(-PAN),
            Action::ScrollRight => self.pan(PAN),
            Action::HalfPageDown => self.scroll_by(half_page),
            Action::HalfPageUp => self.scroll_by(-half_page),
            Action::PageDown => self.scroll_by(self.page() as isize),
            Action::PageUp => self.scroll_by(-(self.page() as isize)),
            Action::Top => self.scroll_to(0),
            Action::Bottom => self.scroll_to(usize::MAX),
            Action::NextFile => self.step_file(true),
            Action::PreviousFile => self.step_file(false),
            Action::NextHunk => self.step_hunk(true),
            Action::PreviousHunk => self.step_hunk(false),
            Action::Select => {}
        }
    }

    /// In the file tree, moving keys move the selection instead of the diff.
    fn handle_files_action(&mut self, action: Action) {
        let last = self.state.files.len().saturating_sub(1);
        match action {
            Action::ScrollDown => self.select_file((self.selected + 1).min(last)),
            Action::ScrollUp => self.select_file(self.selected.saturating_sub(1)),
            Action::Top => self.select_file(0),
            Action::Bottom => self.select_file(last),
            Action::Select => self.focus = Focus::Diff,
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
