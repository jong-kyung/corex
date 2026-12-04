//! Flattens a review into the rows of the main diff view.

use std::ops::Range;

use rexview_core::hunks::{DiffLine, HunkRange, LineKind, extract_patch_hunks};
use rexview_core::repo::{ChangedFile, FileStatus, LoadState, Section, SectionKind};
use rexview_core::summary::LineCount;

use super::comments::CommentRef;
use super::highlight::{Highlighter, LineColors, changed_words};
use super::markdown::Part;
use super::text::{sanitize, width};
use super::viewed::{Folds, Marks};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiffStyle {
    #[default]
    Split,
    Unified,
}

impl DiffStyle {
    pub fn name(self) -> &'static str {
        match self {
            DiffStyle::Split => "split",
            DiffStyle::Unified => "unified",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    /// The header of the file at this index of the review.
    File(usize),
    /// Names a staged or unstaged section when a file has both.
    Section(SectionKind),
    /// Unchanged lines that the patch leaves out.
    Gap(u32),
    Line(CodeLine),
    Pair(Option<CodeLine>, Option<CodeLine>),
    /// Explains a section without text lines, such as a binary file.
    Note(String),
    Spacer,
    /// A walkthrough stop's title, by the stop's place in the walkthrough.
    StopTitle(usize),
    /// The heading of the walkthrough's support section.
    SupportTitle,
    /// One wrapped line of a stop's prose.
    Prose(String),
    /// A file's hunks within a walkthrough stop, with their line counts. A folded card
    /// is only this header.
    Card {
        file: usize,
        section: usize,
        count: LineCount,
        hunks: Vec<String>,
        viewed: bool,
        folded: bool,
    },
    /// Lines between two hunks of a card that include hunks of other stops.
    Skipped(u32),
    /// One line of a review thread's or a draft's card, under the line it is about.
    Comment {
        reference: CommentRef,
        text: String,
        kind: CardLine,
        /// Whether a draft's line is gone from the pull request.
        outdated: bool,
        /// In split style, the side of the line the card is under, whose half it shows in.
        old_side: Option<bool>,
    },
    /// In split style, a line of a card on each side of a line, side by side: the old
    /// side's on the left and the new side's on the right, both `Comment`s.
    Beside(Box<(Row, Row)>),
}

impl Row {
    /// The card lines a row shows: none, one, or two side by side.
    pub fn card_lines(&self) -> impl Iterator<Item = &Row> {
        let (one, two) = match self {
            Row::Comment { .. } => (Some(self), None),
            Row::Beside(pair) => (Some(&pair.0), Some(&pair.1)),
            _ => (None, None),
        };
        one.into_iter().chain(two)
    }

    pub fn is_gap(&self) -> bool {
        matches!(
            self,
            Row::Comment {
                kind: CardLine::Gap,
                ..
            }
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CardLine {
    /// Who wrote a comment or asked a question, or who is writing, at the top of what
    /// they wrote.
    Author,
    Agent,
    Question,
    Text(Vec<Part>),
    Code,
    /// That the answer isn't in yet.
    Waiting,
    /// A line of why the answer failed.
    Failed,
    Input,
    /// The space between two cards, or two comments of a thread.
    Gap,
}

/// A hunk line with its syntax colors and the words that changed against its pair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeLine {
    pub line: DiffLine,
    /// Colors on the new side, or on the old side for a deleted line.
    pub colors: LineColors,
    /// Colors of a context line on the old side when they differ, such as a line the
    /// change moved out of a block comment.
    pub old_colors: Option<LineColors>,
    /// Byte ranges of `line.text` that differ from the paired line.
    pub changed: Vec<Range<usize>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hunk {
    pub range: HunkRange,
    pub header: String,
    pub lines: Vec<CodeLine>,
}

/// The hunks of every section by file and section, highlighted once so switching
/// styles only regroups rows. Sections without text have no hunks.
pub type Code = Vec<Vec<Vec<Hunk>>>;

fn has_text(section: &Section) -> bool {
    section.load_state == LoadState::Ready && !section.binary
}

// shortcut: highlights every hunk up front; highlight on demand if large reviews open slowly.
pub fn highlight(files: &[ChangedFile], highlighter: &Highlighter) -> Code {
    files
        .iter()
        .map(|file| {
            file.sections
                .iter()
                .map(|section| match has_text(section) {
                    false => Vec::new(),
                    true => extract_patch_hunks(&section.patch)
                        .into_iter()
                        .map(|hunk| Hunk {
                            range: hunk.range,
                            lines: code_lines(&file.path, hunk.lines(), highlighter),
                            header: hunk.header,
                        })
                        .collect(),
                })
                .collect()
        })
        .collect()
}

/// Colors each side of a hunk as continuous text, so multi-line constructs keep their
/// colors, and marks changed words between each deleted line and its added pair.
fn code_lines(path: &str, lines: Vec<DiffLine>, highlighter: &Highlighter) -> Vec<CodeLine> {
    let old_side = lines
        .iter()
        .filter(|line| line.kind != LineKind::Added)
        .map(|line| line.text.as_str());
    let new_side = lines
        .iter()
        .filter(|line| line.kind != LineKind::Deleted)
        .map(|line| line.text.as_str());
    let mut old_colors = highlighter.lines(path, old_side).into_iter();
    let mut new_colors = highlighter.lines(path, new_side).into_iter();
    let mut code: Vec<CodeLine> = lines
        .into_iter()
        .map(|line| {
            let (colors, old) = match line.kind {
                LineKind::Deleted => (old_colors.next(), None),
                LineKind::Added => (new_colors.next(), None),
                LineKind::Context => {
                    let (old, new) = (old_colors.next(), new_colors.next());
                    (new.clone(), old.filter(|old| Some(old) != new.as_ref()))
                }
            };
            CodeLine {
                line,
                colors: colors.unwrap_or_default(),
                old_colors: old,
                changed: Vec::new(),
            }
        })
        .collect();
    for (deleted, added) in pairs(&code) {
        let (old, new) = changed_words(&code[deleted].line.text, &code[added].line.text);
        code[deleted].changed = old;
        code[added].changed = new;
    }
    code
}

/// Pairs each deleted line with the added line at the same place in the run that
/// follows it, which is how split style lines them up.
fn pairs(lines: &[CodeLine]) -> Vec<(usize, usize)> {
    let mut pairs = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        let deleted_start = index;
        while index < lines.len() && lines[index].line.kind == LineKind::Deleted {
            index += 1;
        }
        let added_start = index;
        while index < lines.len() && lines[index].line.kind == LineKind::Added {
            index += 1;
        }
        pairs.extend((deleted_start..added_start).zip(added_start..index));
        if index == deleted_start {
            index += 1;
        }
    }
    pairs
}

#[derive(Debug, Clone, Default)]
pub struct Rows {
    pub rows: Vec<Row>,
    /// The first row of each item: files in the tree view, stops and then the support
    /// section in the walkthrough view.
    pub item_starts: Vec<usize>,
    /// The first row of every hunk, in order.
    pub hunk_starts: Vec<usize>,
    /// The widest line number, for the gutter.
    pub number_width: usize,
    /// The widest code line in terminal cells, which bounds sideways scrolling.
    pub longest_line: usize,
    /// The width prose was wrapped to, or 0 when the rows don't depend on width.
    pub wrap_width: u16,
}

/// The cells a card has in a diff `width` cells wide: all of them, or in split style
/// those of its line's half.
pub fn side_cells(width: usize, old_side: Option<bool>) -> usize {
    let half = width.saturating_sub(1) / 2;
    match old_side {
        None => width,
        Some(true) => half,
        Some(false) => width.saturating_sub(half + 1),
    }
}

/// What a file's header calls it: its path, and the one it had when it was renamed.
pub fn file_title(file: &ChangedFile) -> String {
    match (&file.old_path, file.status) {
        (Some(old_path), FileStatus::Renamed) => format!("{} ← {old_path}", file.path),
        _ => file.path.clone(),
    }
}

/// The title of a file's card in a walkthrough, naming its section when it has more.
pub fn card_title(file: &ChangedFile, section: usize) -> String {
    let mut title = file.path.clone();
    if file.sections.len() > 1 {
        let label = match file.sections[section].kind {
            SectionKind::Commit => "committed",
            SectionKind::PullRequest => "pull request",
            SectionKind::Staged => "staged",
            SectionKind::Unstaged => "unstaged",
        };
        title.push_str(&format!(" · {label}"));
    }
    title
}

/// The rows of the file tree view. A folded file is only its header.
pub fn build(
    files: &[ChangedFile],
    code: &Code,
    style: DiffStyle,
    marks: &Marks,
    folds: &Folds,
    shown: &[bool],
    unfold: bool,
) -> Rows {
    let mut out = Rows::default();
    let mut largest = 0;
    for (index, file) in files.iter().enumerate() {
        out.item_starts.push(out.rows.len());
        if shown.get(index) == Some(&false) {
            continue;
        }
        out.rows.push(Row::File(index));
        if !unfold && folds.folded(&file.path, &[], marks.files.get(index) == Some(&true)) {
            out.rows.push(Row::Spacer);
            continue;
        }
        for (section, hunks) in file.sections.iter().zip(&code[index]) {
            if file.sections.len() > 1 {
                out.rows.push(Row::Section(section.kind));
            }
            if !has_text(section) || hunks.is_empty() {
                out.rows
                    .push(Row::Note(note(file, section.summary.as_deref())));
                continue;
            }
            let mut next_old = 1;
            for hunk in hunks {
                let gap = hunk.range.old_start().saturating_sub(next_old);
                if gap > 0 {
                    out.rows.push(Row::Gap(gap));
                }
                next_old = hunk.range.old_end();
                out.hunk_starts.push(out.rows.len());
                for code_line in &hunk.lines {
                    let line = &code_line.line;
                    out.longest_line = out.longest_line.max(width(&sanitize(&line.text)));
                    largest = [line.old, line.new]
                        .into_iter()
                        .flatten()
                        .fold(largest, u32::max);
                }
                push_lines(&mut out.rows, hunk.lines.clone(), style);
            }
        }
        out.rows.push(Row::Spacer);
    }
    out.number_width = largest.to_string().len().max(3);
    out
}

fn note(file: &ChangedFile, summary: Option<&str>) -> String {
    if let Some(summary) = summary {
        return summary.to_owned();
    }
    match (&file.old_path, file.status) {
        (Some(old_path), FileStatus::Renamed) => {
            format!("Renamed from {old_path} without content changes.")
        }
        _ => "No textual changes.".to_owned(),
    }
}

/// Adds hunk lines. Split style pairs each run of deletions with the additions after it.
pub(super) fn push_lines(rows: &mut Vec<Row>, lines: Vec<CodeLine>, style: DiffStyle) {
    if style == DiffStyle::Unified {
        rows.extend(lines.into_iter().map(Row::Line));
        return;
    }
    let mut deleted: Vec<CodeLine> = Vec::new();
    let mut added: Vec<CodeLine> = Vec::new();
    let flush = |rows: &mut Vec<Row>, deleted: &mut Vec<CodeLine>, added: &mut Vec<CodeLine>| {
        let count = deleted.len().max(added.len());
        let mut left = deleted.drain(..);
        let mut right = added.drain(..);
        for _ in 0..count {
            rows.push(Row::Pair(left.next(), right.next()));
        }
    };
    for line in lines {
        match line.line.kind {
            LineKind::Deleted if !added.is_empty() => {
                flush(rows, &mut deleted, &mut added);
                deleted.push(line);
            }
            LineKind::Deleted => deleted.push(line),
            LineKind::Added => added.push(line),
            LineKind::Context => {
                flush(rows, &mut deleted, &mut added);
                rows.push(Row::Pair(Some(line.clone()), Some(line)));
            }
        }
    }
    flush(rows, &mut deleted, &mut added);
}
