//! Review state and input handling, kept apart from drawing so it can be tested.

use std::collections::HashMap;
use std::time::Instant;

use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::{Position, Rect};
use rexview_core::hunks::LineKind;
use rexview_core::repo::{ReviewState, SectionKind};
use rexview_core::summary::{Category, LineCount, category, line_count};
use rexview_core::walkthrough::Walkthrough;

use crate::rex::AgentTerminal;

use super::comments::{self, CommentRef, Draft, Drafts, Thread};
use super::highlight::{Highlighter, Mode, Palette};
use super::keys::{Action, Keymap};
use super::narrative::{self, Outline};
use super::rows::{self, CardLine, Code, DiffStyle, Row, Rows};
use super::search::{self, Found, Search};
use super::text;
use super::tree::{self, Entry};
use super::view;
use super::viewed::{self, Change, FileMarks, Folds, Marks, Viewed};
use crate::agent::Progress;
use crate::ask::Target;
use crate::generation::Update;
use rexview_core::repo::pull_request::ReviewEvent;

/// Cells per sideways scroll step.
const PAN: isize = 8;
/// Rows kept between the cursor and the edge it moves toward, as vim's scrolloff.
const MARGIN: usize = 3;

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
    pub purpose: Purpose,
    pub title: String,
    pub text: String,
}

impl Composer {
    /// The line the text is about, unless it edits a draft.
    #[cfg(test)]
    pub fn target(&self) -> Option<&Target> {
        match &self.purpose {
            Purpose::Ask(target) | Purpose::NewDraft(target, _) => Some(target),
            Purpose::EditDraft(_) | Purpose::ReviewBody(_) => None,
        }
    }
}

/// What typed text is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Purpose {
    Ask(Target),
    /// A draft on a line, or on the lines from the second target to the first.
    NewDraft(Target, Option<Target>),
    EditDraft(u64),
    /// The summary of a review, which may be empty.
    ReviewBody(ReviewEvent),
}

impl Purpose {
    /// Whether the text is written under its line. A review's summary has no line, so it
    /// goes in a box at the bottom.
    pub fn inline(&self) -> bool {
        !matches!(self, Purpose::ReviewBody(_))
    }
}

pub struct Choice {
    pub title: String,
    /// Each option's key, what it chooses, and its label.
    pub options: Vec<(char, Chosen, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Chosen {
    Review(ReviewEvent),
    Agent(AgentTerminal),
}

/// Comments on their way to an agent's terminal, which the event loop looks for when
/// `to` is none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outgoing {
    pub count: usize,
    pub text: String,
    pub to: Option<AgentTerminal>,
}

/// Where rexview runs in Rex: its own block, and the block it was opened from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InRex {
    pub own: String,
    pub from: Option<String>,
}

/// Who writes comments when git names nobody, as Codiff calls them.
pub const UNNAMED_AUTHOR: &str = "Git user";

/// Something to send to GitHub, which the event loop sends.
#[derive(Debug, Clone, PartialEq)]
pub enum Send {
    /// One draft as a comment now.
    Comment(u64),
    /// A review with every draft that fits its line, by id.
    Review {
        event: ReviewEvent,
        body: String,
        drafts: Vec<u64>,
    },
}

/// A question asked this session, and its answer once it comes, which a card under its
/// line shows.
pub struct Asked {
    /// Tells this question's answer from a late one to a question it replaced.
    pub id: u64,
    pub target: Target,
    /// The kind of the section the line is in, which a refresh may move.
    pub section: SectionKind,
    pub draft: Option<u64>,
    pub question: String,
    /// The reply, or why there is none.
    pub answer: Option<Result<String, String>>,
    pub started: Instant,
}

/// The rows and positions of the view that isn't showing, kept for switching back.
pub struct Stash {
    rows: Rows,
    scroll: usize,
    cursor: usize,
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
    hunk_ids: Vec<Vec<String>>,
    pub marks: Marks,
    pub folds: Folds,
    /// The first item of each chapter, then the support item.
    chapter_starts: Vec<usize>,
    pub tree: Vec<Entry>,
    pub counts: Vec<LineCount>,
    /// Prod, tests, other, and total line counts.
    pub totals: [LineCount; 4],
    /// The first diff row on screen.
    pub scroll: usize,
    /// The diff row under the cursor, and whether the cursor is on the old side of a
    /// split diff.
    pub cursor: usize,
    pub cursor_old: bool,
    /// Whether the wheel scrolled away from the cursor, over rows that don't take it, so
    /// the view stays until the cursor moves.
    cursor_away: bool,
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
    pub links: Vec<view::ShownLink>,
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
    /// Whether the review is being read again.
    pub refreshing: bool,
    /// Pull request files whose viewed mark the reviewer changed, waiting to go to
    /// GitHub, and why the last one couldn't.
    pub viewed_sync: Vec<Change>,
    pub viewed_error: Option<String>,
    /// The agent and model that answer questions, such as `claude sonnet`.
    pub agent: String,
    pub composer: Option<Composer>,
    pub filter: String,
    pub filtering: bool,
    pub search: Option<Search>,
    pub author: String,
    /// The pull request's review threads, and the reviewer's drafts.
    pub threads: Vec<Thread>,
    pub drafts: Drafts,
    /// A draft to edit in `$EDITOR`, which the event loop opens.
    pub external_edit: Option<u64>,
    pub notice: Option<String>,
    /// That a newer rexview is out, and how to get it.
    pub upgrade: Option<String>,
    /// The row a range of lines to comment on starts at.
    pub selection: Option<usize>,
    pub chooser: Option<Choice>,
    /// What to send to GitHub, whether something is on its way, and why the last
    /// sending failed.
    pub send: Option<Send>,
    pub sending: bool,
    pub send_error: Option<String>,
    /// The summary of a review GitHub refused, to start the next try with.
    pub review_summary: String,
    pub answers: Vec<Asked>,
    pub to_copy: Option<String>,
    pub to_send: Option<Outgoing>,
    choosing_agent: Option<Outgoing>,
    pub in_rex: Option<InRex>,
    pub comments_prefix: Option<String>,
    /// The questions no agent has taken yet, by id.
    pub to_ask: Vec<u64>,
    questions: u64,
    mode: Mode,
}

/// How many of a row's lines keep to themselves when the width changes or an answer
/// comes. Each comment's and draft's first line, which names who wrote it, keeps to
/// itself, as does a draft's being edited, but nothing else of a card does, since its
/// text wraps and an answer grows. Nor does a walkthrough's prose or notes. Cards side
/// by side keep what each does. The file tree's notes don't wrap, but they never sit by
/// an answer.
fn kept(row: &Row) -> usize {
    match row {
        Row::Prose(_) | Row::Note(_) => 0,
        Row::Comment {
            reference:
                CommentRef::Thread(_) | CommentRef::Draft(_) | CommentRef::Input { editing: Some(_) },
            kind: CardLine::Author,
            ..
        } => 1,
        Row::Comment { .. } => 0,
        Row::Beside(pair) => kept(&pair.0) + kept(&pair.1),
        _ => 1,
    }
}

/// A row's place among the lines that keep to themselves, and whether the row is all
/// lines that wrap.
fn place(rows: &Rows, row: usize) -> (usize, bool) {
    let before = rows.rows.iter().take(row).map(kept).sum();
    (before, rows.rows.get(row).is_some_and(|row| kept(row) == 0))
}

/// The row at a place again, or the first of the wrapping rows just above it, where a
/// row of them goes.
fn row_at(rows: &Rows, (place, wrapping): (usize, bool)) -> usize {
    let mut before = 0;
    let mut row = rows.rows.len();
    for (at, line) in rows.rows.iter().enumerate() {
        before += kept(line);
        if before > place {
            row = at;
            break;
        }
    }
    while wrapping && row > 0 && kept(&rows.rows[row - 1]) == 0 {
        row -= 1;
    }
    row.min(rows.rows.len().saturating_sub(1))
}

/// Edits a line of text with a key, a plain character typed or Backspace, and says whether
/// the text changed.
fn edit_line(text: &mut String, key: KeyEvent) -> bool {
    match key.code {
        KeyCode::Backspace => text.pop().is_some(),
        KeyCode::Char(character)
            if !key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER) =>
        {
            text.push(character);
            true
        }
        _ => false,
    }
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
        mut viewed: Viewed,
    ) -> Self {
        let code = rows::highlight(&state.files, &Highlighter::new(mode));
        let fingerprints: Vec<String> = state.files.iter().map(viewed::fingerprint).collect();
        // GitHub knows which files of a pull request the reviewer has viewed.
        if let Some(on_github) = state
            .pull_request
            .as_ref()
            .and_then(|pull_request| pull_request.viewed.as_ref())
        {
            for (file, fingerprint) in state.files.iter().zip(&fingerprints) {
                viewed.set_file(file, fingerprint, on_github.contains(&file.path));
            }
        }
        let hunk_ids: Vec<Vec<String>> = state.files.iter().map(viewed::hunk_ids).collect();
        let marks = Marks::new(&viewed, &state.files, &fingerprints, &hunk_ids);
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
        let comments = state
            .pull_request
            .as_ref()
            .map_or(&[][..], |pull_request| &pull_request.comments[..]);
        let threads = comments::threads(comments);
        let mut rows = rows::build(
            &state.files,
            &code,
            style,
            &marks,
            &Folds::default(),
            &[],
            false,
        );
        let cards = comments::Cards {
            comments,
            threads: &threads,
            drafts: &Drafts::in_memory(),
            answers: &[],
            agent: "",
            composing: None,
            author: "",
        };
        comments::attach(&mut rows, &state.files, &code, &cards, true);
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
            hunk_ids,
            marks,
            folds: Folds::default(),
            chapter_starts: Vec::new(),
            code,
            palette: Palette::new(mode),
            tree: tree::build(&state.files, &[]),
            filter: String::new(),
            filtering: false,
            search: None,
            counts,
            totals,
            state,
            keymap,
            label,
            style,
            scroll: 0,
            cursor: 0,
            cursor_away: false,
            cursor_old: false,
            scroll_x: 0,
            selected: 0,
            focus: Focus::Diff,
            show_help: false,
            help_scroll: 0,
            quit: false,
            files_area: Rect::default(),
            diff_area: Rect::default(),
            links: Vec::new(),
            tree_scroll: 0,
            reveal_selection: false,
            status: None,
            can_regenerate: false,
            regenerate: false,
            changed: false,
            refresh: false,
            refresh_error: None,
            refreshing: false,
            viewed_sync: Vec::new(),
            viewed_error: None,
            agent: String::new(),
            composer: None,
            author: UNNAMED_AUTHOR.to_owned(),
            threads,
            drafts: Drafts::in_memory(),
            external_edit: None,
            notice: None,
            upgrade: None,
            selection: None,
            chooser: None,
            send: None,
            sending: false,
            send_error: None,
            review_summary: String::new(),
            answers: Vec::new(),
            to_copy: None,
            to_send: None,
            choosing_agent: None,
            in_rex: None,
            comments_prefix: None,
            to_ask: Vec::new(),
            questions: 0,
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
        // A refresh asked for while this one was being read still runs, and a change found
        // meanwhile still shows.
        next.refresh = self.refresh;
        next.changed = self.changed;
        // The questions stay, since their answers may still be on their way, and so do the
        // drafts, which may sit on lines the new diff still has.
        next.agent = std::mem::take(&mut self.agent);
        next.author = std::mem::take(&mut self.author);
        next.comments_prefix = self.comments_prefix.take();
        next.to_copy = self.to_copy.take();
        next.to_send = self.to_send.take();
        next.choosing_agent = self.choosing_agent.take();
        next.in_rex = self.in_rex.take();
        next.upgrade = self.upgrade.take();
        next.sending = self.sending;
        next.review_summary = std::mem::take(&mut self.review_summary);
        // A message such as "Review submitted." outlives the refresh it asked for.
        next.notice = self.notice.take();
        next.drafts = std::mem::replace(&mut self.drafts, Drafts::in_memory());
        next.filter = std::mem::take(&mut self.filter);
        next.filtering = self.filtering;
        next.search = self.search.take();
        // A file that changed unfolds, as in Codiff.
        let was: HashMap<&str, &str> = self
            .state
            .files
            .iter()
            .zip(&self.fingerprints)
            .map(|(file, fingerprint)| (file.path.as_str(), fingerprint.as_str()))
            .collect();
        let now: HashMap<&str, &str> = next
            .state
            .files
            .iter()
            .zip(&next.fingerprints)
            .map(|(file, fingerprint)| (file.path.as_str(), fingerprint.as_str()))
            .collect();
        next.folds = std::mem::take(&mut self.folds);
        next.folds
            .retain(|path| was.get(path).is_some_and(|was| now.get(path) == Some(was)));
        next.answers = std::mem::take(&mut self.answers);
        next.to_ask = std::mem::take(&mut self.to_ask);
        next.questions = self.questions;
        next.diff_area = self.diff_area;
        next.rows.wrap_width = self.diff_area.width;
        next.rebuild();
        if let Some(index) =
            selected.and_then(|path| next.state.files.iter().position(|file| file.path == path))
        {
            next.select_file(index);
        }
        // A search open through the refresh goes back to its current match.
        next.show_found();
        *self = next;
    }

    /// Shows `walkthrough`, keeping the tree's place for switching back to it.
    pub fn open_walkthrough(&mut self, walkthrough: Walkthrough) {
        if self.search.take().is_some() {
            self.rebuild();
        }
        self.first_files = narrative::first_files(&self.state.files, &walkthrough);
        // A guess before the first frame, which rewraps for the real width.
        let width = if self.diff_area.width > 0 {
            self.diff_area.width
        } else {
            80
        };
        let mut rows = narrative::build(
            &self.state.files,
            &self.code,
            &walkthrough,
            self.style,
            width,
            &self.marks,
            &self.folds,
        );
        self.attach_comments(&mut rows, false);
        self.selection = None;
        // The filter is the file tree's, so typing it ends where the walkthrough opens.
        self.filtering = false;
        let tree = std::mem::replace(&mut self.rows, rows);
        if self.view == View::Tree {
            self.stash = Some(Stash {
                rows: tree,
                scroll: self.scroll,
                cursor: self.cursor,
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
        self.cursor = self.snap(0, true);
        self.reveal_selection = true;
    }

    /// Whether an agent may start on the walkthrough again: one is set up, there are
    /// changes to write about, and it isn't already at work.
    pub fn may_regenerate(&self) -> bool {
        self.can_regenerate && !self.state.files.is_empty() && !self.generating()
    }

    pub fn open_composer(&mut self, purpose: Purpose, title: String, text: String) {
        let inline = purpose.inline();
        self.composer = Some(Composer {
            purpose,
            title,
            text,
        });
        self.rebuild_if_inline(inline);
    }

    fn rebuild_if_inline(&mut self, inline: bool) {
        if inline {
            self.rebuild_keeping_lines();
        }
    }

    /// Takes pasted text into the text box, without control characters other than tabs
    /// and line breaks, as typing gives it. Pasted anywhere else, it does nothing, so its
    /// letters can't act as keys.
    pub fn paste(&mut self, text: &str) {
        // The search and the filter are one line each.
        let line: String = text
            .chars()
            .map(|character| match character {
                '\r' | '\n' => ' ',
                character => character,
            })
            .filter(|character| !character.is_control())
            .collect();
        if let Some(search) = &mut self.search {
            search.query.push_str(&line);
            self.find_from_cursor();
            return;
        }
        if self.filtering {
            let before = self.shown();
            self.filter.push_str(&line);
            self.apply_filter(before);
            return;
        }
        if let Some(composer) = &mut self.composer {
            let text = text.replace("\r\n", "\n").replace('\r', "\n");
            composer.text.extend(
                text.chars()
                    .filter(|c| matches!(c, '\t' | '\n') || !c.is_control()),
            );
            let inline = composer.purpose.inline();
            self.rebuild_if_inline(inline);
        }
    }

    /// Takes a key while a question is being written.
    fn compose(&mut self, key: KeyEvent) {
        let Some(composer) = &mut self.composer else {
            return;
        };
        let inline = composer.purpose.inline();
        match key.code {
            KeyCode::Esc => self.composer = None,
            // Alt+enter breaks the line too, where the terminal can't tell shift+enter.
            KeyCode::Enter
                if key
                    .modifiers
                    .intersects(KeyModifiers::SHIFT | KeyModifiers::ALT) =>
            {
                composer.text.push('\n')
            }
            // A review's summary may be empty.
            KeyCode::Enter if !composer.text.trim().is_empty() || !inline => {
                let Composer { purpose, text, .. } = self.composer.take().expect("composing");
                self.finish_input(purpose, text);
            }
            KeyCode::Backspace => {
                if composer.text.pop().is_none() {
                    return;
                }
            }
            KeyCode::Char(character)
                if !key.modifiers.intersects(
                    KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER,
                ) =>
            {
                composer.text.push(character);
            }
            _ => return,
        }
        self.rebuild_if_inline(inline);
    }

    /// Takes the answer to question `id`, unless a newer question replaced it or its card
    /// was deleted.
    pub fn answer(&mut self, id: u64, answer: Result<String, String>) {
        let Some(asked) = self.answers.iter_mut().find(|asked| asked.id == id) else {
            return;
        };
        asked.answer = Some(answer);
        self.rebuild_keeping_lines();
    }

    pub fn waiting(&self, id: u64) -> bool {
        self.answers
            .iter()
            .any(|asked| asked.id == id && asked.answer.is_none())
    }

    /// The code line in `row`, preferring the old side of a split pair when `old` is
    /// set, with the file and section named by the nearest header above it.
    pub fn target_at(&self, row: usize, old: bool) -> Option<Target> {
        // A split row's side is the column the line sits in, so an unchanged line on the
        // left keeps its old number. A unified line is on the old side when deleted.
        let (line, old_side) = match self.rows.rows.get(row)? {
            Row::Line(code) => (&code.line, code.line.kind == LineKind::Deleted),
            Row::Pair(Some(left), _) if old => (&left.line, true),
            Row::Pair(_, Some(right)) => (&right.line, false),
            Row::Pair(Some(left), None) => (&left.line, true),
            _ => return None,
        };
        let number = if old_side { line.old? } else { line.new? };
        let target = |file: usize, section: usize| Target {
            path: self.state.files[file].path.clone(),
            section,
            line: number,
            old_side,
            text: line.text.clone(),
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

    fn last_row(&self) -> usize {
        self.rows.rows.len().saturating_sub(1)
    }

    fn margin(&self) -> usize {
        MARGIN.min(self.page().saturating_sub(1) / 2)
    }

    /// Selects the item under the cursor, which the sidebar shows.
    fn follow_cursor(&mut self) {
        let item = self.file_at(self.cursor).unwrap_or(0);
        if item != self.selected {
            self.reveal_selection = true;
        }
        self.selected = item;
        self.mark_visited();
    }

    /// Scrolls just enough to show the cursor, as after a resize or a rebuild.
    pub fn reveal_cursor(&mut self) {
        self.cursor = self.cursor.min(self.last_row());
        if self.cursor_away {
            self.scroll = self.scroll.min(self.max_scroll());
            return;
        }
        if self.cursor < self.scroll {
            self.scroll = self.cursor;
        }
        if self.cursor >= self.scroll + self.page() {
            self.scroll = self.cursor + 1 - self.page();
        }
        self.scroll = self.scroll.min(self.max_scroll());
        // The header held at the top covers the first row.
        if self.cursor == self.scroll && self.sticky().is_some() {
            self.scroll -= 1;
        }
    }

    /// The header a file's or card's rows belong to, if `row` is in one.
    pub fn header_of(&self, row: usize) -> Option<usize> {
        self.rows
            .rows
            .get(..=row)?
            .iter()
            .enumerate()
            .rev()
            .find_map(|(above, row)| match row {
                Row::File(_) | Row::Card { .. } => Some(Some(above)),
                Row::StopTitle(_) | Row::SupportTitle | Row::Prose(_) => Some(None),
                _ => None,
            })?
    }

    /// The header held at the top of the diff while its file or card scrolls under it,
    /// as in Codiff, when the first row on screen isn't a header.
    pub fn sticky(&self) -> Option<usize> {
        self.header_of(self.scroll)
            .filter(|header| *header != self.scroll)
    }

    /// The row a cursor moved onto new rows rests on: the nearest one at or above `row`
    /// that takes it within the selected item, or else its first, so it stays in the item
    /// the sidebar shows.
    fn settle(&self, row: usize) -> usize {
        let start = self
            .rows
            .item_starts
            .get(self.selected)
            .copied()
            .unwrap_or(0);
        let end = self
            .rows
            .item_starts
            .get(self.selected + 1)
            .copied()
            .unwrap_or(self.rows.rows.len());
        match self.snap(row, false) {
            at if (start..end).contains(&at) => at,
            _ => self.snap(start, true),
        }
    }

    /// The row nearest `row` that the cursor can rest on, looking forward first or
    /// backward first. Only headers, code, and comments take the cursor, since nothing
    /// can be done on the rest, such as a walkthrough's prose or the space between cards.
    fn snap(&self, row: usize, forward: bool) -> usize {
        let takes = |at: &usize| match &self.rows.rows[*at] {
            Row::File(_) | Row::Card { .. } | Row::Line(_) | Row::Pair(..) => true,
            row @ (Row::Comment { .. } | Row::Beside(_)) => {
                row.card_lines().any(|card| !card.is_gap())
            }
            _ => false,
        };
        let row = row.min(self.last_row());
        if self.rows.rows.is_empty() {
            return row;
        }
        let ahead = || (row..self.rows.rows.len()).find(takes);
        let behind = || (0..=row).rev().find(takes);
        match forward {
            true => ahead().or_else(behind),
            false => behind().or_else(ahead),
        }
        .unwrap_or(row)
    }

    /// Puts the cursor on `row`, or the next row that takes it, without keeping a
    /// margin, as a click does.
    fn move_cursor(&mut self, row: usize) {
        self.cursor_away = false;
        let row = self.snap(row, true);
        // A jump out of the selected hunk lets the selection go.
        if self
            .selection
            .is_some_and(|anchor| !self.one_range(anchor, row))
        {
            self.selection = None;
        }
        self.cursor = row;
        self.reveal_cursor();
        self.follow_cursor();
    }

    /// Moves the cursor by `delta` rows, keeping a margin toward the edge it moves to.
    fn step_cursor(&mut self, mut delta: isize) {
        // A range of lines stays within one hunk of one file, as GitHub takes it, and
        // steps over the comment cards between its lines.
        if let Some(anchor) = self.selection {
            let mut next = self
                .cursor
                .saturating_add_signed(delta)
                .min(self.last_row());
            while matches!(
                self.rows.rows.get(next),
                Some(Row::Comment { .. } | Row::Beside(_))
            ) && let Some(row) = next
                .checked_add_signed(delta.signum())
                .filter(|row| *row <= self.last_row())
            {
                next = row;
            }
            if !self.one_range(anchor, next) {
                return;
            }
            delta = next as isize - self.cursor as isize;
        }
        let next = self.snap(
            self.cursor
                .saturating_add_signed(delta)
                .min(self.last_row()),
            delta > 0,
        );
        delta = next as isize - self.cursor as isize;
        self.cursor = next;
        let (page, margin) = (self.page(), self.margin());
        if delta < 0 && self.cursor < self.scroll + margin {
            self.scroll = self.cursor.saturating_sub(margin);
        }
        if delta > 0 && self.cursor + margin >= self.scroll + page {
            self.scroll = (self.cursor + margin + 1).saturating_sub(page);
        }
        self.scroll = self.scroll.min(self.max_scroll());
        self.move_cursor(self.cursor);
    }

    /// Moves the view and the cursor together, as half and whole pages do.
    fn page_by(&mut self, delta: isize) {
        self.scroll = self
            .scroll
            .saturating_add_signed(delta)
            .min(self.max_scroll());
        // Up stays up, so a page of prose between two cards doesn't send it back.
        let row = self.snap(self.cursor.saturating_add_signed(delta), delta > 0);
        self.move_cursor(row);
    }

    /// Scrolls the view alone, as the wheel does, and pulls the cursor back on screen
    /// inside the margin.
    fn scroll_view(&mut self, delta: isize) {
        self.scroll = self
            .scroll
            .saturating_add_signed(delta)
            .min(self.max_scroll());
        let margin = self.margin();
        let low = match self.scroll {
            0 => 0,
            scroll => scroll + margin,
        };
        let high = match self.scroll >= self.max_scroll() {
            true => self.last_row(),
            false => (self.scroll + self.page()).saturating_sub(margin + 1),
        };
        let high = high.max(low);
        let row = self.cursor.clamp(low, high);
        // Over rows that don't take the cursor, such as long prose, it stays behind
        // rather than pull the view back.
        let row = self.snap(row, row > self.cursor);
        match (low..=high).contains(&row) {
            true => self.move_cursor(row),
            false => self.cursor_away = true,
        }
    }

    /// Puts `row` at the top of the screen with the cursor on it, as moving to a file,
    /// stop, chapter, or hunk does.
    fn jump_to(&mut self, row: usize) {
        self.scroll = row.min(self.max_scroll());
        self.move_cursor(row);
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

    /// The file whose rows contain `row`, if there is one, which a filter that keeps no
    /// file leaves none of.
    fn file_at(&self, row: usize) -> Option<usize> {
        if row >= self.rows.rows.len() {
            return None;
        }
        self.rows
            .item_starts
            .partition_point(|&start| start <= row)
            .checked_sub(1)
    }

    fn select_file(&mut self, index: usize) {
        let Some(&start) = self.rows.item_starts.get(index) else {
            return;
        };
        self.jump_to(start);
        self.reveal_selection = true;
    }

    fn step_file(&mut self, forward: bool) {
        let current = self.selected;
        match forward {
            true => self.select_first(current + 1..self.items()),
            false if self.item_scrolled() => self.select_file(current),
            false => self.select_first((0..current).rev()),
        }
    }

    /// Selects the first of `items` with rows, which a file the filter leaves out has none
    /// of.
    fn select_first(&mut self, mut items: impl Iterator<Item = usize>) {
        let starts = &self.rows.item_starts;
        let first = items.find(|&item| {
            let end = starts
                .get(item + 1)
                .copied()
                .unwrap_or(self.rows.rows.len());
            starts.get(item).is_some_and(|&start| start < end)
        });
        if let Some(item) = first {
            self.select_file(item);
        }
    }

    /// Whether each file passes the file filter, or nothing when it keeps them all.
    fn shown(&self) -> Vec<bool> {
        let needle = self.searching().map(Search::needle);
        if self.filter.trim().is_empty() && needle.is_none() {
            return Vec::new();
        }
        self.state
            .files
            .iter()
            .zip(&self.code)
            .map(|(file, code)| {
                tree::passes(&file.path, &self.filter)
                    && needle
                        .as_ref()
                        .is_none_or(|needle| search::in_file(needle, file, code))
            })
            .collect()
    }

    /// The search, once it has something to find.
    fn searching(&self) -> Option<&Search> {
        self.search.as_ref().filter(|search| !search.is_blank())
    }

    fn type_search(&mut self, key: KeyEvent) {
        let Some(search) = &mut self.search else {
            return;
        };
        match key.code {
            KeyCode::Esc => self.close_search(),
            // Alt+enter goes back too, where the terminal can't tell shift+enter.
            KeyCode::Enter
                if key
                    .modifiers
                    .intersects(KeyModifiers::SHIFT | KeyModifiers::ALT) =>
            {
                self.step_found(false)
            }
            KeyCode::Enter => self.step_found(true),
            _ if edit_line(&mut search.query, key) => self.find_from_cursor(),
            _ => {}
        }
    }

    /// Shows the files with matches for the search as it now is, and goes to the first
    /// match at or after the cursor.
    fn find_from_cursor(&mut self) {
        self.rebuild();
        let cursor = self.cursor;
        if let Some(search) = &mut self.search {
            search.current = search
                .found
                .iter()
                .position(|found| found.row >= cursor)
                .unwrap_or(0);
        }
        self.show_found();
    }

    fn step_found(&mut self, forward: bool) {
        let Some(search) = self
            .search
            .as_mut()
            .filter(|search| !search.found.is_empty())
        else {
            return;
        };
        let count = search.found.len();
        search.current = match forward {
            true => (search.current + 1) % count,
            false => (search.current + count - 1) % count,
        };
        self.show_found();
    }

    fn show_found(&mut self) {
        let Some(found) = self
            .search
            .as_ref()
            .and_then(|search| search.found.get(search.current))
            .cloned()
        else {
            return;
        };
        self.cursor_old = self.style == DiffStyle::Split && found.old_side;
        self.move_cursor(found.row);
        self.scroll_to_found(&found);
    }

    fn scroll_to_found(&mut self, found: &Found) {
        let text = match &self.rows.rows[found.row] {
            Row::Line(code) => Some(&code.line.text),
            Row::Pair(old, new) => match found.old_side {
                true => old.as_ref(),
                false => new.as_ref(),
            }
            .map(|code| &code.line.text),
            _ => None,
        };
        let (Some(text), Some(at)) = (text, found.at.first()) else {
            return;
        };
        let start = text::width(&text::sanitize(&text[..at.start]));
        let end = start + text::width(&text::sanitize(&text[at.clone()]));
        let room = self.code_width();
        if start < self.scroll_x || end > self.scroll_x + room {
            self.scroll_x = start.saturating_sub(room / 4).min(self.max_scroll_x());
        }
    }

    fn close_search(&mut self) {
        let line = self.target_at(self.cursor, self.cursor_old);
        let file = self.file_at(self.cursor);
        // A folded file the search opened stays open while the cursor is on its line.
        if line.is_some()
            && let Some(file) = file
        {
            let (path, viewed) = (&self.state.files[file].path, self.marks.files[file]);
            if self.folds.folded(path, &[], viewed) {
                self.folds.toggle(path, &[], viewed);
            }
        }
        self.search = None;
        self.rebuild();
        let Some(file) = file else {
            return;
        };
        // The line is among its file's rows, which are all that need looking through.
        let starts = &self.rows.item_starts;
        let rows = starts.get(file).copied().unwrap_or(0)
            ..starts
                .get(file + 1)
                .copied()
                .unwrap_or(self.rows.rows.len());
        let row = line.and_then(|line| {
            rows.into_iter()
                .find(|&row| self.target_at(row, line.old_side).as_ref() == Some(&line))
        });
        match row {
            Some(row) => self.move_cursor(row),
            None => self.select_file(file),
        }
    }

    fn type_filter(&mut self, key: KeyEvent) {
        let before = self.shown();
        match key.code {
            KeyCode::Esc => {
                self.filter.clear();
                self.filtering = false;
            }
            KeyCode::Enter => {
                self.filtering = false;
                return;
            }
            _ if edit_line(&mut self.filter, key) => {}
            _ => return,
        }
        self.apply_filter(before);
    }

    /// Shows only the files the filter keeps, unless they are the ones it kept `before`.
    fn apply_filter(&mut self, before: Vec<bool>) {
        if self.shown() == before {
            return;
        }
        self.rebuild();
        self.follow_cursor();
        self.reveal_selection = true;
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
            true => starts.iter().find(|&&start| start > self.cursor),
            false => starts.iter().rev().find(|&&start| start < self.cursor),
        };
        if let Some(&target) = target {
            self.jump_to(target);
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

    /// Whether the cursor is past the first row of the selected item it can rest on.
    fn item_scrolled(&self) -> bool {
        self.rows
            .item_starts
            .get(self.selected)
            .is_some_and(|&start| self.snap(start, true) < self.cursor)
    }

    fn build_walkthrough_rows(&self, width: u16) -> Option<Rows> {
        let walkthrough = self.walkthrough.as_ref()?;
        let mut rows = narrative::build(
            &self.state.files,
            &self.code,
            walkthrough,
            self.style,
            width,
            &self.marks,
            &self.folds,
        );
        self.attach_comments(&mut rows, false);
        Some(rows)
    }

    /// Puts review threads, drafts, and answers under their lines; `tree` also shows
    /// drafts whose line is gone under their file.
    fn attach_comments(&self, rows: &mut Rows, tree: bool) {
        let comments = self
            .state
            .pull_request
            .as_ref()
            .map_or(&[][..], |pull_request| &pull_request.comments[..]);
        let cards = comments::Cards {
            comments,
            threads: &self.threads,
            drafts: &self.drafts,
            answers: &self.answers,
            agent: &self.agent,
            composing: self
                .composer
                .as_ref()
                .map(|composer| (&composer.purpose, composer.text.as_str())),
            author: &self.author,
        };
        comments::attach(rows, &self.state.files, &self.code, &cards, tree);
    }

    /// Takes the pull request's saved drafts.
    pub fn set_drafts(&mut self, drafts: Drafts) {
        self.drafts = drafts;
        self.rebuild();
    }

    /// The line of a card the cursor is on, which beside another card is the one on the
    /// cursor's side.
    fn card_at_cursor(&self) -> Option<&Row> {
        let card = match self.rows.rows.get(self.cursor)? {
            row @ Row::Comment { .. } => row,
            Row::Beside(pair) if self.cursor_old => &pair.0,
            Row::Beside(pair) => &pair.1,
            _ => return None,
        };
        // The space between cards belongs to none of them.
        Some(card).filter(|card| !card.is_gap())
    }

    /// The comment card the cursor is on, if any.
    fn comment_at_cursor(&self) -> Option<CommentRef> {
        match self.card_at_cursor()? {
            Row::Comment { reference, .. } => Some(*reference),
            _ => None,
        }
    }

    /// Whether rows `a` and `b` are code lines of one hunk, which one comment can span.
    fn one_range(&self, a: usize, b: usize) -> bool {
        let hunk = |row: usize| self.rows.hunk_starts.partition_point(|&start| start <= row);
        let (Some(first), Some(last)) = (
            self.target_at(a, self.cursor_old),
            self.target_at(b, self.cursor_old),
        ) else {
            return false;
        };
        first.path == last.path && first.section == last.section && hunk(a) == hunk(b)
    }

    /// The lines selected, as the first and the last, or the cursor's line alone.
    fn selected_lines(&self) -> Option<(Target, Option<Target>)> {
        let Some(anchor) = self.selection else {
            return self
                .target_at(self.cursor, self.cursor_old)
                .map(|target| (target, None));
        };
        if !self.one_range(anchor, self.cursor) {
            return None;
        }
        let (first, last) = (anchor.min(self.cursor), anchor.max(self.cursor));
        let last = self.target_at(last, self.cursor_old)?;
        let first = self.target_at(first, self.cursor_old)?;
        Some((last, Some(first)))
    }

    /// Asks which review to submit.
    fn choose_review(&mut self) {
        let drafts = comments::sendable(&self.state.files, &self.code, &self.drafts).len();
        let choice = Choice {
            title: match drafts {
                1 => "Submit a review with 1 comment".to_owned(),
                count => format!("Submit a review with {count} comments"),
            },
            options: vec![
                ('c', Chosen::Review(ReviewEvent::Comment), "Comment".into()),
                ('a', Chosen::Review(ReviewEvent::Approve), "Approve".into()),
                (
                    'r',
                    Chosen::Review(ReviewEvent::RequestChanges),
                    "Request changes".into(),
                ),
            ],
        };
        self.chooser = Some(choice);
    }

    /// Takes what GitHub accepted: its drafts are gone, and a refresh shows the comments.
    /// `drafts` are the drafts as they went out, so one edited, or deleted and written
    /// anew, meanwhile stays.
    pub fn sent(&mut self, send: Send, drafts: &[Draft]) {
        self.send_error = None;
        self.drafts.sent(drafts);
        let message = match (send, self.drafts.drafts.len()) {
            (Send::Comment(_), _) => "Comment sent.".to_owned(),
            (Send::Review { .. }, 0) => "Review submitted.".to_owned(),
            (Send::Review { .. }, 1) => "Review submitted. 1 draft wasn't sent.".to_owned(),
            (Send::Review { .. }, left) => format!("Review submitted. {left} drafts weren't sent."),
        };
        self.review_summary.clear();
        self.notice = Some(message);
        self.refresh = true;
        self.rebuild();
    }

    /// Takes what GitHub refused, keeping a review's summary for the next try.
    pub fn send_failed(&mut self, send: Send, error: String) {
        if let Send::Review { body, .. } = send {
            self.review_summary = body;
        }
        self.send_error = Some(error);
    }

    /// Takes the review chosen, and asks for its summary.
    fn finish_pick(&mut self, chosen: Chosen) {
        match chosen {
            Chosen::Review(event) => {
                let title = "Review summary, which may be empty".to_owned();
                let summary = self.review_summary.clone();
                self.open_composer(Purpose::ReviewBody(event), title, summary);
            }
            Chosen::Agent(to) => {
                if let Some(outgoing) = self.choosing_agent.take() {
                    self.to_send = Some(Outgoing {
                        to: Some(to),
                        ..outgoing
                    });
                }
            }
        }
    }

    /// Asks which agent's terminal takes the comments, when there are several.
    pub fn choose_agent(&mut self, outgoing: Outgoing, agents: Vec<AgentTerminal>) {
        let unit = if outgoing.count == 1 {
            "comment"
        } else {
            "comments"
        };
        let options = ('1'..='9')
            .zip(agents)
            .map(|(key, agent)| {
                // Agents of one kind tell apart by the end of their block's id.
                let end = &agent.block[agent.block.len().saturating_sub(4)..];
                let label = format!("{} …{end}", agent.agent);
                (key, Chosen::Agent(agent), label)
            })
            .collect();
        self.chooser = Some(Choice {
            title: format!("Send {} {unit} to", outgoing.count),
            options,
        });
        self.choosing_agent = Some(outgoing);
    }

    /// Copies the comments for the reviewer to paste, saying why when they were meant to
    /// go to an agent's terminal.
    pub fn copy_comments(&mut self, outgoing: Outgoing, why: Option<String>) {
        let unit = if outgoing.count == 1 {
            "comment"
        } else {
            "comments"
        };
        self.notice = Some(match why {
            Some(why) => format!("Copied {} {unit}, since {why}.", outgoing.count),
            None => format!("Copied {} {unit}.", outgoing.count),
        });
        self.to_copy = Some(outgoing.text);
    }

    pub fn sent_comments(&mut self, outgoing: &Outgoing, agent: &str) {
        let unit = if outgoing.count == 1 {
            "comment"
        } else {
            "comments"
        };
        self.notice = Some(format!(
            "Pasted {} {unit} into {agent}, to send from there.",
            outgoing.count
        ));
    }

    fn outdated_at_cursor(&self) -> bool {
        matches!(
            self.card_at_cursor(),
            Some(Row::Comment { outdated: true, .. })
        )
    }

    fn draft_at_cursor(&self) -> Option<u64> {
        match self.comment_at_cursor()? {
            CommentRef::Draft(id) => Some(id),
            CommentRef::Thread(_) | CommentRef::Answer(_) | CommentRef::Input { .. } => None,
        }
    }

    /// Takes the text asked for.
    pub fn finish_input(&mut self, purpose: Purpose, text: String) {
        let text = text.trim().to_owned();
        if let Purpose::ReviewBody(event) = purpose {
            let drafts = comments::sendable(&self.state.files, &self.code, &self.drafts)
                .iter()
                .map(|draft| draft.id)
                .collect();
            self.send = Some(Send::Review {
                event,
                body: text,
                drafts,
            });
            return;
        }
        if text.is_empty() {
            return;
        }
        match purpose {
            Purpose::Ask(target) => self.ask_about(target, None, text),
            Purpose::NewDraft(target, start) => {
                let section = self
                    .state
                    .pull_request
                    .is_none()
                    .then(|| self.section_of(&target));
                self.drafts.add(Draft {
                    id: 0,
                    path: target.path,
                    line: target.line,
                    old_side: target.old_side,
                    start_line: start.as_ref().map(|start| start.line),
                    start_old_side: start.is_some_and(|start| start.old_side),
                    text: Some(target.text),
                    body: text,
                    section,
                });
                self.rebuild_keeping_lines();
            }
            Purpose::ReviewBody(_) => {}
            Purpose::EditDraft(id) => {
                self.drafts.edit(id, text);
                self.rebuild_keeping_lines();
            }
        }
    }

    /// The kind of the section `target` is in.
    fn section_of(&self, target: &Target) -> SectionKind {
        self.state
            .files
            .iter()
            .find(|file| file.path == target.path)
            .and_then(|file| file.sections.get(target.section))
            .map_or(SectionKind::Unstaged, |section| section.kind)
    }

    /// The question asked about `target`, or about `draft`, which a new one replaces.
    fn asked_about(&self, target: &Target, draft: Option<u64>) -> Option<&Asked> {
        let section = self.section_of(target);
        self.answers.iter().find(|asked| match draft {
            Some(_) => asked.draft == draft,
            None => {
                asked.draft.is_none()
                    && (&asked.target.path, asked.target.old_side, asked.target.line)
                        == (&target.path, target.old_side, target.line)
                    && asked.section == section
            }
        })
    }

    /// Asks for a question about `target`, unless one about it still waits.
    fn ask_line(&mut self, target: Target) {
        if !self.still_waiting(&target, None) {
            let title = format!("Ask {} about {}", self.agent, target.label());
            self.open_composer(Purpose::Ask(target), title, String::new());
        }
    }

    /// Whether a question about `target` or `draft` still waits, which says so.
    fn still_waiting(&mut self, target: &Target, draft: Option<u64>) -> bool {
        let waiting = self
            .asked_about(target, draft)
            .is_some_and(|asked| asked.answer.is_none());
        if waiting {
            self.notice = Some(format!("Still waiting for {}.", self.agent));
        }
        waiting
    }

    /// Asks the agent `question` about `target` or `draft`, in place of what was asked
    /// about it before, as Codiff keeps one answer to a note, unless that still waits.
    fn ask_about(&mut self, target: Target, draft: Option<u64>, question: String) {
        if self.still_waiting(&target, draft) {
            return;
        }
        if let Some(id) = self.asked_about(&target, draft).map(|asked| asked.id) {
            self.answers.retain(|asked| asked.id != id);
        }
        self.questions += 1;
        let section = self.section_of(&target);
        self.answers.push(Asked {
            id: self.questions,
            target,
            section,
            draft,
            question,
            answer: None,
            started: Instant::now(),
        });
        self.to_ask.push(self.questions);
        self.rebuild_keeping_lines();
    }

    /// Puts the cursor on the card of the last question asked, in the other view if this
    /// one doesn't show its line.
    fn show_last_answer(&mut self) {
        let Some(id) = self.answers.last().map(|asked| asked.id) else {
            self.notice = Some("No question asked yet.".to_owned());
            return;
        };
        let card = |rows: &Rows| {
            rows.rows.iter().position(|row| {
                row.card_lines().any(|card| {
                    matches!(card, Row::Comment { reference: CommentRef::Answer(at), .. } if *at == id)
                })
            })
        };
        if card(&self.rows).is_none()
            && self
                .stash
                .as_ref()
                .is_some_and(|stash| card(&stash.rows).is_some())
        {
            self.toggle_view();
        }
        match card(&self.rows) {
            Some(row) => {
                self.focus = Focus::Diff;
                if let Row::Beside(pair) = &self.rows.rows[row] {
                    self.cursor_old = !matches!(
                        pair.1,
                        Row::Comment { reference: CommentRef::Answer(at), .. } if at == id
                    );
                }
                self.move_cursor(row);
            }
            None => self.notice = Some("The last question's line is hidden.".to_owned()),
        }
    }

    pub fn rewrap(&mut self, width: u16) {
        if self.rows.wrap_width == width {
            return;
        }
        self.rows.wrap_width = width;
        let cards = !self.threads.is_empty()
            || !self.drafts.drafts.is_empty()
            || !self.answers.is_empty()
            || self.composer.is_some();
        if self.view == View::Walkthrough || cards {
            self.rebuild_keeping_lines();
        }
    }

    pub fn set_style(&mut self, style: DiffStyle) {
        self.style = style;
        self.rebuild();
    }

    /// Marks or unmarks what the cursor is on: a file in the tree, or a card in the
    /// walkthrough.
    fn toggle_viewed(&mut self) {
        match self.view {
            View::Tree => {
                let Some(file) = self.file_at(self.cursor) else {
                    return;
                };
                // The cursor rests on the header, which stays when the file collapses.
                self.cursor = self.rows.item_starts[file];
                self.toggle_file_viewed(file);
            }
            View::Walkthrough => {
                if let Some(header) = self.card_at(self.cursor) {
                    self.cursor = header;
                    self.toggle_header_viewed(header);
                }
            }
        }
    }

    /// The header row of the walkthrough card that `row` is in, if any.
    fn card_at(&self, row: usize) -> Option<usize> {
        self.header_of(row)
            .filter(|header| matches!(self.rows.rows[*header], Row::Card { .. }))
    }

    fn toggle_file_viewed(&mut self, file: usize) {
        self.folds.clear(&self.state.files[file].path, &[]);
        let before = self.viewed.clone();
        self.viewed
            .toggle_file(&self.state.files[file], &self.fingerprints[file]);
        self.refresh_marks(&before);
    }

    fn marks(&self) -> Marks {
        Marks::new(
            &self.viewed,
            &self.state.files,
            &self.fingerprints,
            &self.hunk_ids,
        )
    }

    /// Recomputes the marks after the reviewer changed them from `before`, and queues
    /// each file whose whole-file mark flipped for GitHub when this is a pull request,
    /// with its own marks before and after, so a failure can bring back card marks too.
    fn refresh_marks(&mut self, before: &Viewed) {
        let was = std::mem::take(&mut self.marks.files);
        self.marks = self.marks();
        if self.state.pull_request.is_some() {
            for ((file, was), now) in self.state.files.iter().zip(was).zip(&self.marks.files) {
                if was != *now {
                    self.viewed_sync.push(Change {
                        path: file.path.clone(),
                        viewed: *now,
                        before: before.file_marks(file),
                        after: self.viewed.file_marks(file),
                    });
                }
            }
        }
        self.rebuild();
    }

    /// Notes a mark GitHub saved, so a refresh can tell when GitHub changes it again.
    pub fn saved_viewed(&mut self, path: &str, viewed: bool) {
        self.viewed_error = None;
        if let Some(on_github) = self
            .state
            .pull_request
            .as_mut()
            .and_then(|pull_request| pull_request.viewed.as_mut())
        {
            match viewed {
                true => on_github.insert(path.to_owned()),
                false => on_github.remove(path),
            };
        }
    }

    /// Puts a file's marks back as GitHub last had them after saving the reviewer's mark
    /// failed.
    pub fn restore_viewed(&mut self, path: &str, marks: &FileMarks, error: String) {
        if let Some(index) = self.state.files.iter().position(|file| file.path == path) {
            self.viewed.put_file_marks(&self.state.files[index], marks);
            self.marks = self.marks();
            self.rebuild();
        }
        self.viewed_error = Some(format!(
            "Could not sync Viewed for {path} with GitHub: {error}"
        ));
    }

    /// Marks or unmarks the file or card whose header is `row`, as its checkbox does.
    fn toggle_header_viewed(&mut self, row: usize) {
        match self.rows.rows.get(row).cloned() {
            Some(Row::File(file)) => self.toggle_file_viewed(file),
            Some(Row::Card { file, hunks, .. }) => {
                self.folds.clear(&self.state.files[file].path, &hunks);
                let before = self.viewed.clone();
                self.viewed
                    .toggle_hunks(&self.state.files[file], &self.fingerprints[file], &hunks);
                self.refresh_marks(&before);
            }
            _ => {}
        }
    }

    /// Folds or unfolds the file or card the cursor is in, from its header.
    fn toggle_fold(&mut self) {
        let Some(header) = self.header_of(self.cursor) else {
            return;
        };
        self.cursor = header;
        let (path, hunks, viewed) = match &self.rows.rows[header] {
            Row::File(file) => (
                &self.state.files[*file].path,
                &[][..],
                self.marks.files[*file],
            ),
            Row::Card {
                file,
                hunks,
                viewed,
                ..
            } => (&self.state.files[*file].path, &hunks[..], *viewed),
            _ => return,
        };
        self.folds.toggle(path, hunks, viewed);
        self.rebuild();
    }

    /// Rebuilds the rows after only the rows that wrap changed, as when the width changes
    /// or an answer comes in, keeping the cursor, the view, and a selection on their lines.
    fn rebuild_keeping_lines(&mut self) {
        let (cursor, scroll) = (
            place(&self.rows, self.cursor),
            place(&self.rows, self.scroll),
        );
        let selection = self.selection.map(|anchor| place(&self.rows, anchor));
        let stashed = self.stash.as_ref().map(|stash| {
            (
                place(&stash.rows, stash.cursor),
                place(&stash.rows, stash.scroll),
            )
        });
        self.rebuild();
        self.cursor = row_at(&self.rows, cursor);
        self.scroll = row_at(&self.rows, scroll);
        self.selection = selection.map(|anchor| row_at(&self.rows, anchor));
        if let (Some(stash), Some((cursor, scroll))) = (&mut self.stash, stashed) {
            stash.cursor = row_at(&stash.rows, cursor);
            stash.scroll = row_at(&stash.rows, scroll);
        }
    }

    /// Rebuilds the rows of both views after the style or the viewed marks change.
    fn rebuild(&mut self) {
        // The rows a selection began at may move.
        self.selection = None;
        // An answer stays while its draft does, or while its line keeps its number and code.
        let (files, code, drafts) = (&self.state.files, &self.code, &self.drafts);
        self.answers.retain(|asked| match asked.draft {
            Some(id) => drafts.get(id).is_some(),
            None => {
                let target = &asked.target;
                let at = files.iter().position(|file| file.path == target.path);
                let section = at.and_then(|at| {
                    let sections = &files[at].sections;
                    sections
                        .iter()
                        .position(|section| section.kind == asked.section)
                });
                at.zip(section).is_some_and(|place| {
                    comments::has_line(code, place, target.old_side, target.line, &target.text)
                })
            }
        });
        let shown = self.shown();
        self.tree = tree::build(&self.state.files, &shown);
        // A file with matches opens, as in Codiff.
        let unfold = self.searching().is_some();
        let mut tree = rows::build(
            &self.state.files,
            &self.code,
            self.style,
            &self.marks,
            &self.folds,
            &shown,
            unfold,
        );
        tree.wrap_width = match (self.view, &self.stash) {
            (View::Walkthrough, Some(stash)) => stash.rows.wrap_width,
            _ => self.rows.wrap_width,
        };
        self.attach_comments(&mut tree, true);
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
            stash.cursor = rebase(&stash.rows, &rows, stash.cursor, stash.selected);
            stash.rows = rows;
        }
        self.scroll = rebase(&self.rows, &active, self.scroll, self.selected);
        self.cursor = rebase(&self.rows, &active, self.cursor, self.selected);
        self.rows = active;
        self.cursor = self.settle(self.cursor);
        self.reveal_cursor();
        if let Some(search) = self.search.as_mut().filter(|_| self.view == View::Tree) {
            search.find_in(&self.rows, &self.state.files);
        }
    }

    /// Switches between the walkthrough and the file tree, each keeping its place.
    pub fn toggle_view(&mut self) {
        let Some(stash) = &mut self.stash else { return };
        self.selection = None;
        std::mem::swap(&mut self.rows, &mut stash.rows);
        std::mem::swap(&mut self.scroll, &mut stash.scroll);
        std::mem::swap(&mut self.cursor, &mut stash.cursor);
        std::mem::swap(&mut self.selected, &mut stash.selected);
        std::mem::swap(&mut self.tree_scroll, &mut stash.list_scroll);
        self.view = if self.view == View::Walkthrough {
            View::Tree
        } else {
            View::Walkthrough
        };
        self.scroll_x = 0;
        self.reveal_selection = true;
        // The hidden view's cursor was rebased onto rows that may not take it.
        self.cursor = self.settle(self.cursor);
        self.reveal_cursor();
    }

    pub fn handle_key(&mut self, key: KeyEvent) {
        // Raw mode turns off the interrupt signal, so Ctrl-C always quits whatever the keymap says.
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            self.quit = true;
            return;
        }
        self.notice = None;
        if self.composer.is_some() {
            self.compose(key);
            return;
        }
        if self.filtering {
            self.type_filter(key);
            return;
        }
        if self.search.is_some() {
            self.type_search(key);
            return;
        }
        if let Some(chooser) = &self.chooser {
            let chosen = match key.code {
                KeyCode::Char(character) => chooser
                    .options
                    .iter()
                    .find(|(key, ..)| *key == character)
                    .map(|(_, chosen, _)| chosen.clone()),
                _ => None,
            };
            if chosen.is_some() || key.code == KeyCode::Esc {
                self.chooser = None;
            }
            match chosen {
                Some(chosen) => self.finish_pick(chosen),
                // Comments with nowhere chosen to go stay where they are.
                None if key.code == KeyCode::Esc => self.choosing_agent = None,
                None => {}
            }
            return;
        }
        if key.code == KeyCode::Esc && self.selection.take().is_some() {
            return;
        }
        if self.show_help {
            // The scrolling keys move through a help too tall for the screen; others close it.
            match self.keymap.action(key) {
                Some(Action::MoveDown) => self.help_scroll += 1,
                Some(Action::MoveUp) => self.help_scroll = self.help_scroll.saturating_sub(1),
                _ => self.show_help = false,
            }
            return;
        }
        let Some(action) = self.keymap.action(key) else {
            return;
        };
        // A key acts on the cursor, so it comes back into view to show what it acted on.
        self.cursor_away = false;
        let half_page = (self.page() / 2) as isize;
        match action {
            Action::Quit => self.quit = true,
            Action::FilterFiles => {
                if self.view == View::Walkthrough {
                    self.toggle_view();
                }
                self.filtering = true;
            }
            Action::SearchDiffs => {
                if self.view == View::Walkthrough {
                    self.toggle_view();
                }
                self.search = Some(Search::default());
            }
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
            Action::ToggleCollapse => self.toggle_fold(),
            Action::Regenerate => self.regenerate = self.may_regenerate(),
            Action::Refresh => self.refresh = true,
            Action::Ask => {
                // A draft is asked about as it is, as Codiff's Ask does, unless its line is gone.
                if self.outdated_at_cursor() {
                    self.notice = Some("This draft's line is gone; edit or delete it.".to_owned());
                    return;
                }
                let asking = match self.draft_at_cursor().and_then(|id| self.drafts.get(id)) {
                    Some(draft) => {
                        let sections = self
                            .state
                            .files
                            .iter()
                            .find(|file| file.path == draft.path)
                            .map(|file| &file.sections[..])
                            .unwrap_or_default();
                        let section = sections
                            .iter()
                            .position(|section| Some(section.kind) == draft.section)
                            .unwrap_or_default();
                        let target = Target {
                            path: draft.path.clone(),
                            section,
                            line: draft.line,
                            old_side: draft.old_side,
                            text: draft.text.clone().unwrap_or_default(),
                        };
                        Some((target, Some((draft.id, draft.body.clone()))))
                    }
                    None => self
                        .target_at(self.cursor, self.cursor_old)
                        .map(|target| (target, None)),
                };
                let Some((target, draft)) = asking else {
                    return;
                };
                match draft {
                    Some((id, question)) => self.ask_about(target, Some(id), question),
                    None => self.ask_line(target),
                }
            }
            Action::Comment => match self.selected_lines() {
                Some((last, first)) => {
                    let label = match &first {
                        Some(first) if first.line != last.line => {
                            format!("{}:{}-{}", last.path, first.line, last.line)
                        }
                        _ => last.label(),
                    };
                    self.selection = None;
                    let title = format!("Comment on {label}");
                    self.open_composer(Purpose::NewDraft(last, first), title, String::new());
                }
                None => {
                    if self.selection.take().is_some() {
                        self.notice = Some("A comment's lines stay within one hunk.".to_owned());
                    }
                }
            },
            Action::SelectRange => {
                self.selection = match self.selection {
                    Some(_) => None,
                    None => self
                        .target_at(self.cursor, self.cursor_old)
                        .map(|_| self.cursor),
                };
            }
            Action::SendComment => match self.draft_at_cursor() {
                Some(_) if self.state.pull_request.is_none() => {
                    let notice = "Comments go to GitHub only on a pull request.";
                    self.notice = Some(match self.keymap.labels(Action::SendComments).first() {
                        Some(key) => format!("{notice} {key} sends them to the agent."),
                        None => notice.to_owned(),
                    });
                }
                _ if self.sending => self.notice = Some("Still sending.".to_owned()),
                Some(_) if self.outdated_at_cursor() => {
                    self.notice = Some("This draft's line is gone; edit or delete it.".to_owned())
                }
                Some(id) => self.send = Some(Send::Comment(id)),
                None => {}
            },
            Action::SubmitReview => match &self.state.pull_request {
                None => self.notice = Some("Reviews are for pull requests.".to_owned()),
                Some(_) if self.sending => self.notice = Some("Still sending.".to_owned()),
                Some(_) => self.choose_review(),
            },
            Action::SendComments => {
                let prefix = self.comments_prefix.as_deref();
                let written =
                    comments::review_comments(&self.state.files, &self.code, &self.drafts, prefix);
                let Some((count, text)) = written else {
                    self.notice = Some("No comments to send.".to_owned());
                    return;
                };
                let outgoing = Outgoing {
                    count,
                    text,
                    to: None,
                };
                match &self.in_rex {
                    Some(_) if self.to_send.is_some() => {
                        self.notice = Some("Still sending the comments.".to_owned())
                    }
                    Some(_) => self.to_send = Some(outgoing),
                    None => self.copy_comments(outgoing, None),
                }
            }
            Action::EditComment => {
                if let Some(draft) = self.draft_at_cursor().and_then(|id| self.drafts.get(id)) {
                    let title = format!("Edit the comment on {}", draft.label());
                    let (id, body) = (draft.id, draft.body.clone());
                    self.open_composer(Purpose::EditDraft(id), title, body);
                }
            }
            Action::EditCommentExternally => self.external_edit = self.draft_at_cursor(),
            Action::DeleteComment => match self.comment_at_cursor() {
                Some(CommentRef::Draft(id)) => {
                    self.drafts.remove(id);
                    self.rebuild();
                }
                Some(CommentRef::Answer(id)) => {
                    self.answers.retain(|asked| asked.id != id);
                    self.rebuild();
                }
                _ => {}
            },
            Action::SwitchSide => {
                if self.style == DiffStyle::Split {
                    self.cursor_old = !self.cursor_old;
                }
            }
            Action::ShowAnswer => self.show_last_answer(),
            _ if self.focus == Focus::Files => self.handle_files_action(action),
            Action::MoveDown => self.step_cursor(1),
            Action::MoveUp => self.step_cursor(-1),
            Action::ScrollLeft => self.pan(-PAN),
            Action::ScrollRight => self.pan(PAN),
            Action::HalfPageDown => self.page_by(half_page),
            Action::HalfPageUp => self.page_by(-half_page),
            Action::PageDown => self.page_by(self.page() as isize),
            Action::PageUp => self.page_by(-(self.page() as isize)),
            Action::Top => self.jump_to(0),
            Action::Bottom => {
                self.scroll = self.max_scroll();
                self.move_cursor(self.last_row());
            }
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
        let (selected, items) = (self.selected, self.items());
        match action {
            Action::MoveDown => self.select_first(selected + 1..items),
            Action::MoveUp => self.select_first((0..selected).rev()),
            Action::Top => self.select_first(0..items),
            Action::Bottom => self.select_first((0..items).rev()),
            Action::Select => self.focus = Focus::Diff,
            Action::NextChapter => self.step_chapter(true),
            Action::PreviousChapter => self.step_chapter(false),
            _ => {}
        }
    }

    pub fn handle_mouse(&mut self, mouse: MouseEvent) {
        // The help or text being written takes the mouse, so nothing reaches the diff
        // beneath. The wheel scrolls the help, as its keys do.
        if self.show_help {
            match mouse.kind {
                MouseEventKind::ScrollDown => self.help_scroll += 1,
                MouseEventKind::ScrollUp => self.help_scroll = self.help_scroll.saturating_sub(1),
                _ => {}
            }
            return;
        }
        if self.composer.is_some() || self.filtering || self.search.is_some() {
            return;
        }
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
            MouseEventKind::ScrollDown => self.scroll_view(3),
            MouseEventKind::ScrollUp => self.scroll_view(-3),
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
                let row = match (mouse.row == self.diff_area.y, self.sticky()) {
                    (true, Some(header)) => header,
                    _ => self.scroll + usize::from(mouse.row - self.diff_area.y),
                };
                if row >= self.rows.rows.len() || self.snap(row, true) != row {
                    return;
                }
                // A header's checkbox marks it viewed, and the rest of it folds it.
                if matches!(self.rows.rows[row], Row::File(_) | Row::Card { .. }) {
                    self.move_cursor(row);
                    match view::on_checkbox(self.diff_area.right() - mouse.column) {
                        true => self.toggle_header_viewed(row),
                        false => self.toggle_fold(),
                    }
                    return;
                }
                self.cursor_old = self.style == DiffStyle::Split
                    && mouse.column < self.diff_area.x + self.diff_area.width / 2;
                self.move_cursor(row);
                // A click on code asks about that line, on the side clicked.
                if let Some(target) = self.target_at(row, self.cursor_old) {
                    self.ask_line(target);
                }
            }
            _ => {}
        }
    }
}
