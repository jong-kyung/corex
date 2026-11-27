//! Review state and input handling, kept apart from drawing so it can be tested.

use std::time::Instant;

use corex_core::hunks::LineKind;
use corex_core::repo::ReviewState;
use corex_core::summary::{Category, LineCount, category, line_count};
use corex_core::walkthrough::Walkthrough;
use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::{Position, Rect};

use super::highlight::{Highlighter, Mode, Palette};
use super::keys::{Action, Keymap};
use super::narrative::{self, Outline};
use super::rows::{self, Code, DiffStyle, Row, Rows};
use super::tree::{self, Entry};
use super::viewed::{self, Marks, Viewed};
use crate::agent::Progress;
use crate::ask::Target;
use crate::generation::Update;

/// Cells per sideways scroll step.
const PAN: isize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Diff,
    Files,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Walkthrough,
    Tree,
}

/// What is happening to the walkthrough an agent is writing.
pub enum Status {
    Generating {
        /// The agent and model, such as `claude sonnet`.
        agent: String,
        progress: Progress,
        started: Instant,
    },
    /// What went wrong, in a sentence.
    Failed(String),
}

/// A question being written, and the line it is about.
pub struct Composer {
    pub target: Target,
    pub text: String,
}

/// The last question asked, and its answer once it comes.
pub struct Asked {
    pub target: Target,
    pub question: String,
    /// The reply, or why there is none.
    pub answer: Option<Result<String, String>>,
    pub started: Instant,
}

/// The rows and positions of the view that isn't showing, kept for switching back.
pub struct Stash {
    rows: Rows,
    scroll: usize,
    selected: usize,
    list_scroll: usize,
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
    pub walkthrough: Option<Walkthrough>,
    pub view: View,
    /// The other view's state, when there is a walkthrough to switch to.
    pub stash: Option<Stash>,
    /// The rows of the view that is showing.
    pub rows: Rows,
    /// The walkthrough sidebar and the width its text wraps to.
    pub outline: Vec<Outline>,
    pub outline_width: u16,
    /// Which walkthrough items, stops then support, have been shown.
    pub visited: Vec<bool>,
    /// The first file each stop shows, worked out once for the next-stop footer.
    pub first_files: Vec<String>,
    pub viewed: Viewed,
    /// Each file's fingerprint, which viewed marks are checked against.
    fingerprints: Vec<String>,
    pub marks: Marks,
    /// The first item of each chapter, then the support item.
    chapter_starts: Vec<usize>,
    pub tree: Vec<Entry>,
    pub counts: Vec<LineCount>,
    /// Prod, tests, other, and total line counts.
    pub totals: [LineCount; 4],
    /// The first diff row on screen.
    pub scroll: usize,
    /// How many cells the code is scrolled sideways.
    pub scroll_x: usize,
    /// The item highlighted in the sidebar: a file in the tree, a stop in the walkthrough.
    pub selected: usize,
    pub focus: Focus,
    pub show_help: bool,
    /// The first help line on screen, for terminals too short to show all of it.
    pub help_scroll: usize,
    pub quit: bool,
    /// Where the last frame put the sidebar list and the diff, for scrolling and clicks.
    pub files_area: Rect,
    pub diff_area: Rect,
    /// The first sidebar line on screen.
    pub tree_scroll: usize,
    /// Set when the selection changes, so the next frame scrolls the tree to it. Wheel
    /// scrolling leaves it alone so the tree can move away from the selection.
    pub reveal_selection: bool,
    pub status: Option<Status>,
    /// Whether an agent can write the walkthrough again, and whether the user asked.
    pub can_regenerate: bool,
    pub regenerate: bool,
    /// Whether the working tree changed since the review was read, and whether the user
    /// asked to read it again.
    pub changed: bool,
    pub refresh: bool,
    /// Why the last refresh failed, kept apart from the agent's status so neither hides
    /// the other and a refresh that works again clears it.
    pub refresh_error: Option<String>,
    /// The agent and model that answer questions, such as `claude sonnet`.
    pub agent: String,
    pub composer: Option<Composer>,
    pub asked: Option<Asked>,
    /// Whether the user asked a question that no agent has taken yet.
    pub ask: bool,
    pub show_answer: bool,
    pub answer_scroll: usize,
    mode: Mode,
}

/// Moves a scroll position from `old` rows to `new` ones, keeping its offset within the
/// selected item and staying inside that item.
fn rebase(old: &Rows, new: &Rows, scroll: usize, selected: usize) -> usize {
    let offset = old
        .item_starts
        .get(selected)
        .map_or(0, |&start| scroll.saturating_sub(start));
    let start = new.item_starts.get(selected).copied().unwrap_or(0);
    let end = new
        .item_starts
        .get(selected + 1)
        .copied()
        .unwrap_or(new.rows.len());
    (start + offset).min(end.saturating_sub(1).max(start))
}

impl App {
    pub fn new(
        state: ReviewState,
        label: String,
        style: DiffStyle,
        keymap: Keymap,
        mode: Mode,
        walkthrough: Option<Walkthrough>,
        viewed: Viewed,
    ) -> Self {
        let code = rows::highlight(&state.files, &Highlighter::new(mode));
        let fingerprints: Vec<String> = state.files.iter().map(viewed::fingerprint).collect();
        let marks = Marks::new(&viewed, &state.files, &fingerprints);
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
        let rows = rows::build(&state.files, &code, style, &marks);
        let mut app = Self {
            rows,
            view: View::Tree,
            stash: None,
            walkthrough: None,
            outline: Vec::new(),
            outline_width: 0,
            visited: Vec::new(),
            first_files: Vec::new(),
            viewed,
            fingerprints,
            marks,
            chapter_starts: Vec::new(),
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
            status: None,
            can_regenerate: false,
            regenerate: false,
            changed: false,
            refresh: false,
            refresh_error: None,
            agent: String::new(),
            composer: None,
            asked: None,
            ask: false,
            show_answer: false,
            answer_scroll: 0,
            mode,
        };
        if let Some(walkthrough) = walkthrough {
            app.open_walkthrough(walkthrough);
        }
        app
    }

    /// Shows `state` in place of the review, with no walkthrough. The diff style, focus,
    /// keys, and viewed marks stay, and so does the selected file in the tree, even when
    /// the tree is hidden behind a walkthrough.
    pub fn reload(&mut self, state: ReviewState) {
        // A walkthrough on screen keeps the tree's selection in the stash.
        let selected = match (self.view, &self.stash) {
            (View::Tree, _) => Some(self.selected),
            (View::Walkthrough, Some(stash)) => Some(stash.selected),
            (View::Walkthrough, None) => None,
        };
        let selected = selected
            .and_then(|index| self.state.files.get(index))
            .map(|file| file.path.clone());
        let keymap = std::mem::take(&mut self.keymap);
        let viewed = std::mem::replace(&mut self.viewed, Viewed::in_memory());
        let label = std::mem::take(&mut self.label);
        let mut next = App::new(state, label, self.style, keymap, self.mode, None, viewed);
        next.focus = self.focus;
        next.can_regenerate = self.can_regenerate;
        // The last question stays, since its answer may still be on its way.
        next.agent = std::mem::take(&mut self.agent);
        next.asked = self.asked.take();
        next.diff_area = self.diff_area;
        if let Some(index) =
            selected.and_then(|path| next.state.files.iter().position(|file| file.path == path))
        {
            next.select_file(index);
        }
        *self = next;
    }

    /// Shows `walkthrough`, keeping the tree's place for switching back to it.
    pub fn open_walkthrough(&mut self, walkthrough: Walkthrough) {
        self.first_files = narrative::first_files(&self.state.files, &walkthrough);
        // A guess before the first frame, which rewraps for the real width.
        let width = if self.diff_area.width > 0 {
            self.diff_area.width
        } else {
            80
        };
        let rows = narrative::build(
            &self.state.files,
            &self.code,
            &walkthrough,
            self.style,
            width,
            &self.marks,
        );
        let tree = std::mem::replace(&mut self.rows, rows);
        if self.view == View::Tree {
            self.stash = Some(Stash {
                rows: tree,
                scroll: self.scroll,
                selected: self.selected,
                list_scroll: self.tree_scroll,
            });
        }
        self.visited = vec![false; self.rows.item_starts.len()];
        if let Some(first) = self.visited.first_mut() {
            *first = true;
        }
        let stops = narrative::stops(&walkthrough);
        self.chapter_starts.clear();
        for (item, (chapter, _)) in stops.iter().enumerate() {
            if self.chapter_starts.len() <= *chapter {
                self.chapter_starts.push(item);
            }
        }
        if !walkthrough.support.is_empty() {
            self.chapter_starts.push(stops.len());
        }
        self.walkthrough = Some(walkthrough);
        self.view = View::Walkthrough;
        self.outline_width = 0;
        (self.scroll, self.scroll_x, self.selected, self.tree_scroll) = (0, 0, 0, 0);
        self.reveal_selection = true;
    }

    /// Whether an agent may start on the walkthrough again: one is set up, there are
    /// changes to write about, and it isn't already at work.
    pub fn may_regenerate(&self) -> bool {
        self.can_regenerate && !self.state.files.is_empty() && !self.generating()
    }

    fn open_composer(&mut self, target: Target) {
        self.composer = Some(Composer {
            target,
            text: String::new(),
        });
    }

    /// Takes a key while a question is being written.
    fn compose(&mut self, key: KeyEvent) {
        let Some(composer) = &mut self.composer else {
            return;
        };
        match key.code {
            KeyCode::Esc => self.composer = None,
            KeyCode::Enter if !composer.text.trim().is_empty() => {
                let Composer { target, text } = self.composer.take().expect("composing");
                self.asked = Some(Asked {
                    target,
                    question: text.trim().to_owned(),
                    answer: None,
                    started: Instant::now(),
                });
                self.ask = true;
                self.show_answer = true;
                self.answer_scroll = 0;
            }
            KeyCode::Backspace => {
                composer.text.pop();
            }
            KeyCode::Char(character)
                if !key.modifiers.intersects(
                    KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER,
                ) =>
            {
                composer.text.push(character);
            }
            _ => {}
        }
    }

    /// Takes the answer to the last question.
    pub fn answer(&mut self, answer: Result<String, String>) {
        if let Some(asked) = &mut self.asked {
            asked.answer = Some(answer);
        }
    }

    /// The code line in `row`, preferring the old side of a split pair when `old` is
    /// set, with the file and section named by the nearest header above it.
    pub fn target_at(&self, row: usize, old: bool) -> Option<Target> {
        let line = match self.rows.rows.get(row)? {
            Row::Line(code) => &code.line,
            Row::Pair(Some(left), _) if old => &left.line,
            Row::Pair(_, Some(right)) => &right.line,
            Row::Pair(Some(left), None) => &left.line,
            _ => return None,
        };
        let old_side = line.kind == LineKind::Deleted;
        let number = if old_side { line.old? } else { line.new? };
        let target = |file: usize, section: usize| Target {
            path: self.state.files[file].path.clone(),
            section,
            line: number,
            old_side,
        };
        let mut kind = None;
        for above in self.rows.rows[..row].iter().rev() {
            match above {
                Row::Card { file, section, .. } => return Some(target(*file, *section)),
                Row::Section(section_kind) => {
                    kind.get_or_insert(*section_kind);
                }
                Row::File(file) => {
                    let sections = &self.state.files[*file].sections;
                    let section = kind
                        .and_then(|kind| sections.iter().position(|section| section.kind == kind))
                        .unwrap_or(0);
                    return Some(target(*file, section));
                }
                _ => {}
            }
        }
        None
    }

    pub fn generating(&self) -> bool {
        matches!(self.status, Some(Status::Generating { .. }))
    }

    /// Takes news of the walkthrough an agent is writing.
    pub fn update(&mut self, update: Update) {
        match update {
            Update::Progress(progress) => {
                if let Some(Status::Generating { progress: now, .. }) = &mut self.status {
                    *now = progress;
                }
            }
            Update::Done(Ok(walkthrough)) => {
                self.status = None;
                self.open_walkthrough(walkthrough);
            }
            Update::Done(Err(error)) => {
                self.status = Some(Status::Failed(format!("Walkthrough failed: {error}")));
            }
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
        self.mark_visited();
    }

    /// Records that the selected walkthrough item has been shown.
    fn mark_visited(&mut self) {
        if self.view == View::Walkthrough
            && let Some(visited) = self.visited.get_mut(self.selected)
        {
            *visited = true;
        }
    }

    fn items(&self) -> usize {
        self.rows.item_starts.len()
    }

    fn scroll_by(&mut self, delta: isize) {
        self.scroll_to(self.scroll.saturating_add_signed(delta));
    }

    /// The file whose rows contain `row`.
    fn file_at(&self, row: usize) -> Option<usize> {
        self.rows
            .item_starts
            .partition_point(|&start| start <= row)
            .checked_sub(1)
    }

    fn select_file(&mut self, index: usize) {
        let Some(&start) = self.rows.item_starts.get(index) else {
            return;
        };
        self.scroll_to(start);
        // The last items may not reach the top of the screen, so keep the choice.
        self.selected = index;
        self.reveal_selection = true;
        self.mark_visited();
    }

    fn step_file(&mut self, forward: bool) {
        if self.items() == 0 {
            return;
        }
        // The selection, not the top row, because the last items may not reach the top.
        let current = self.selected;
        let target = match forward {
            true => (current + 1).min(self.items() - 1),
            false if self.rows.item_starts[current] < self.scroll => current,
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

    /// Moves to the next chapter's first stop, or back to this chapter's first stop and
    /// then the previous chapter's. The support section counts as the last chapter.
    fn step_chapter(&mut self, forward: bool) {
        if self.view != View::Walkthrough {
            return;
        }
        let starts = &self.chapter_starts;
        let target = match forward {
            true => starts.iter().find(|&&start| start > self.selected),
            false => starts.iter().rev().find(|&&start| {
                start < self.selected || (start == self.selected && self.item_scrolled())
            }),
        };
        if let Some(&target) = target {
            self.select_file(target);
        }
    }

    /// Whether the view is scrolled past the start of the selected item.
    fn item_scrolled(&self) -> bool {
        self.rows
            .item_starts
            .get(self.selected)
            .is_some_and(|&start| start < self.scroll)
    }

    fn build_walkthrough_rows(&self, width: u16) -> Option<Rows> {
        let walkthrough = self.walkthrough.as_ref()?;
        Some(narrative::build(
            &self.state.files,
            &self.code,
            walkthrough,
            self.style,
            width,
            &self.marks,
        ))
    }

    /// Rewraps the walkthrough for a new width, keeping the place within the selected item.
    pub fn rewrap(&mut self, width: u16) {
        if self.view != View::Walkthrough || self.rows.wrap_width == width {
            return;
        }
        let Some(rows) = self.build_walkthrough_rows(width) else {
            return;
        };
        self.scroll = rebase(&self.rows, &rows, self.scroll, self.selected);
        self.rows = rows;
    }

    pub fn set_style(&mut self, style: DiffStyle) {
        self.style = style;
        self.rebuild();
    }

    /// Marks or unmarks the selected file, or every card of the selected walkthrough
    /// stop: all of them are unmarked when all are viewed, and marked otherwise.
    fn toggle_viewed(&mut self) {
        match self.view {
            View::Tree => {
                if self.selected < self.state.files.len() {
                    self.toggle_file_viewed(self.selected);
                }
            }
            View::Walkthrough => {
                let Some(&start) = self.rows.item_starts.get(self.selected) else {
                    return;
                };
                let end = self
                    .rows
                    .item_starts
                    .get(self.selected + 1)
                    .copied()
                    .unwrap_or(self.rows.rows.len());
                let cards: Vec<(usize, Vec<String>, bool)> = self.rows.rows[start..end]
                    .iter()
                    .filter_map(|row| match row {
                        Row::Card {
                            file,
                            hunks,
                            viewed,
                            ..
                        } => Some((*file, hunks.clone(), *viewed)),
                        _ => None,
                    })
                    .collect();
                let all_viewed = cards.iter().all(|(_, _, viewed)| *viewed);
                for (file, hunks, viewed) in cards {
                    if viewed == all_viewed {
                        self.viewed.toggle_hunks(
                            &self.state.files[file],
                            &self.fingerprints[file],
                            &hunks,
                        );
                    }
                }
                self.refresh_marks();
            }
        }
    }

    fn toggle_file_viewed(&mut self, file: usize) {
        self.viewed
            .toggle_file(&self.state.files[file], &self.fingerprints[file]);
        self.refresh_marks();
    }

    fn refresh_marks(&mut self) {
        self.marks = Marks::new(&self.viewed, &self.state.files, &self.fingerprints);
        self.rebuild();
    }

    /// A click on a file or card header toggles that file or card, like a checkbox.
    fn click_header(&mut self, row: usize) {
        match self.rows.rows.get(row).cloned() {
            Some(Row::File(file)) => self.toggle_file_viewed(file),
            Some(Row::Card { file, hunks, .. }) => {
                self.viewed
                    .toggle_hunks(&self.state.files[file], &self.fingerprints[file], &hunks);
                self.refresh_marks();
            }
            _ => {}
        }
    }

    /// Rebuilds the rows of both views after the style or the viewed marks change.
    fn rebuild(&mut self) {
        let tree = rows::build(&self.state.files, &self.code, self.style, &self.marks);
        let (active, stashed) = match self.view {
            View::Tree => {
                let width = self.stash.as_ref().map(|stash| stash.rows.wrap_width);
                (
                    tree,
                    width.and_then(|width| self.build_walkthrough_rows(width)),
                )
            }
            View::Walkthrough => (
                self.build_walkthrough_rows(self.rows.wrap_width)
                    .unwrap_or_default(),
                Some(tree),
            ),
        };
        // The hidden view keeps its place within its selected item, as the shown one does.
        if let (Some(stash), Some(rows)) = (&mut self.stash, stashed) {
            stash.scroll = rebase(&stash.rows, &rows, stash.scroll, stash.selected);
            stash.rows = rows;
        }
        self.scroll = rebase(&self.rows, &active, self.scroll, self.selected);
        self.rows = active;
        let max = self.max_scroll();
        self.scroll = self.scroll.min(max);
    }

    /// Switches between the walkthrough and the file tree, each keeping its place.
    pub fn toggle_view(&mut self) {
        let Some(stash) = &mut self.stash else { return };
        std::mem::swap(&mut self.rows, &mut stash.rows);
        std::mem::swap(&mut self.scroll, &mut stash.scroll);
        std::mem::swap(&mut self.selected, &mut stash.selected);
        std::mem::swap(&mut self.tree_scroll, &mut stash.list_scroll);
        self.view = if self.view == View::Walkthrough {
            View::Tree
        } else {
            View::Walkthrough
        };
        self.scroll_x = 0;
        self.reveal_selection = true;
    }

    pub fn handle_key(&mut self, key: KeyEvent) {
        // Raw mode turns off the interrupt signal, so Ctrl-C always quits whatever the keymap says.
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            self.quit = true;
            return;
        }
        if self.composer.is_some() {
            self.compose(key);
            return;
        }
        if self.show_answer {
            match self.keymap.action(key) {
                Some(Action::ScrollDown) => self.answer_scroll += 1,
                Some(Action::ScrollUp) => self.answer_scroll = self.answer_scroll.saturating_sub(1),
                _ => self.show_answer = false,
            }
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
            Action::ToggleView => self.toggle_view(),
            Action::ToggleViewed => self.toggle_viewed(),
            Action::Regenerate => self.regenerate = self.may_regenerate(),
            Action::Refresh => self.refresh = true,
            Action::Ask => {
                // The first code line on screen, as there is no cursor to point with.
                let top = self.scroll..self.scroll + self.page();
                if let Some(target) = top.into_iter().find_map(|row| self.target_at(row, false)) {
                    self.open_composer(target);
                }
            }
            Action::ShowAnswer => {
                self.show_answer = self.asked.is_some();
                self.answer_scroll = 0;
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
            Action::NextChapter => self.step_chapter(true),
            Action::PreviousChapter => self.step_chapter(false),
            Action::Select => {}
        }
    }

    /// In the file tree, moving keys move the selection instead of the diff.
    fn handle_files_action(&mut self, action: Action) {
        let last = self.items().saturating_sub(1);
        match action {
            Action::ScrollDown => self.select_file((self.selected + 1).min(last)),
            Action::ScrollUp => self.select_file(self.selected.saturating_sub(1)),
            Action::Top => self.select_file(0),
            Action::Bottom => self.select_file(last),
            Action::Select => self.focus = Focus::Diff,
            Action::NextChapter => self.step_chapter(true),
            Action::PreviousChapter => self.step_chapter(false),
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
                let item = match self.view {
                    View::Tree => match self.tree.get(entry) {
                        Some(Entry::File { index, .. }) => Some(*index),
                        _ => None,
                    },
                    View::Walkthrough => self.outline.get(entry).and_then(Outline::item),
                };
                if let Some(item) = item {
                    self.select_file(item);
                    self.focus = Focus::Files;
                }
            }
            MouseEventKind::Down(MouseButton::Left) if self.diff_area.contains(position) => {
                self.focus = Focus::Diff;
                let row = self.scroll + usize::from(mouse.row - self.diff_area.y);
                self.click_header(row);
                // A click on code asks about that line, on the side clicked in a split diff.
                let old = self.style == DiffStyle::Split
                    && mouse.column < self.diff_area.x + self.diff_area.width / 2;
                if let Some(target) = self.target_at(row, old) {
                    self.open_composer(target);
                }
            }
            _ => {}
        }
    }
}
