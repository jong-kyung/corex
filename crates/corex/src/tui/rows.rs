//! Flattens a review into the rows of the main diff view.

use corex_core::hunks::{DiffLine, LineKind, extract_patch_hunks};
use corex_core::repo::{ChangedFile, FileStatus, LoadState, SectionKind};

use super::text::{sanitize, width};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffStyle {
    Split,
    Unified,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    /// The header of the file at this index of the review.
    File(usize),
    /// Names a staged or unstaged section when a file has both.
    Section(SectionKind),
    /// Unchanged lines that the patch leaves out.
    Gap(u32),
    Line(DiffLine),
    Pair(Option<DiffLine>, Option<DiffLine>),
    /// Explains a section without text lines, such as a binary file.
    Note(String),
    Spacer,
}

#[derive(Debug, Clone, Default)]
pub struct Rows {
    pub rows: Vec<Row>,
    /// The row of each file's header, by file index.
    pub file_starts: Vec<usize>,
    /// The first row of every hunk, in order.
    pub hunk_starts: Vec<usize>,
    /// The widest line number, for the gutter.
    pub number_width: usize,
    /// The widest code line in terminal cells, which bounds sideways scrolling.
    pub longest_line: usize,
}

pub fn build(files: &[ChangedFile], style: DiffStyle) -> Rows {
    let mut out = Rows::default();
    let mut largest = 0;
    for (index, file) in files.iter().enumerate() {
        out.file_starts.push(out.rows.len());
        out.rows.push(Row::File(index));
        for section in &file.sections {
            if file.sections.len() > 1 {
                out.rows.push(Row::Section(section.kind));
            }
            let hunks = extract_patch_hunks(&section.patch);
            if section.load_state != LoadState::Ready || section.binary || hunks.is_empty() {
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
                let lines = hunk.lines();
                out.longest_line = lines
                    .iter()
                    .map(|line| width(&sanitize(&line.text)))
                    .fold(out.longest_line, usize::max);
                largest = lines
                    .iter()
                    .flat_map(|line| [line.old, line.new])
                    .flatten()
                    .fold(largest, u32::max);
                push_lines(&mut out.rows, lines, style);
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
fn push_lines(rows: &mut Vec<Row>, lines: Vec<DiffLine>, style: DiffStyle) {
    if style == DiffStyle::Unified {
        rows.extend(lines.into_iter().map(Row::Line));
        return;
    }
    let mut deleted: Vec<DiffLine> = Vec::new();
    let mut added: Vec<DiffLine> = Vec::new();
    let flush = |rows: &mut Vec<Row>, deleted: &mut Vec<DiffLine>, added: &mut Vec<DiffLine>| {
        let count = deleted.len().max(added.len());
        let mut left = deleted.drain(..);
        let mut right = added.drain(..);
        for _ in 0..count {
            rows.push(Row::Pair(left.next(), right.next()));
        }
    };
    for line in lines {
        match line.kind {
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
