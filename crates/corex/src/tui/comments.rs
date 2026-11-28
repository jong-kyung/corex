//! Review comments of a pull request, the reviewer's drafts, and the rows that show them
//! under their lines.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use corex_core::hunks::{DiffLine, LineKind};
use corex_core::repo::ChangedFile;
use corex_core::repo::pull_request::ReviewComment;
use serde::{Deserialize, Serialize};

use super::rows::{Row, Rows};
use super::viewed::replace_file;

/// Lines of a comment's body a card shows before the rest waits for the popup.
const CARD_LINES: usize = 3;

/// A comment the reviewer is writing, kept until it is sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Draft {
    pub id: u64,
    pub path: String,
    pub line: u32,
    pub old_side: bool,
    /// Where a comment on several lines starts.
    #[serde(default)]
    pub start_line: Option<u32>,
    pub body: String,
}

impl Draft {
    pub fn label(&self) -> String {
        let side = if self.old_side { " (old)" } else { "" };
        match self.start_line {
            Some(start) => format!("{}:{start}-{}{side}", self.path, self.line),
            None => format!("{}:{}{side}", self.path, self.line),
        }
    }
}

/// The drafts of one pull request, saved in `$XDG_STATE_HOME/corex/drafts.json` by the
/// pull request's URL so they outlive corex.
pub struct Drafts {
    store: Option<PathBuf>,
    url: String,
    pub drafts: Vec<Draft>,
}

impl Drafts {
    /// Drafts kept in memory only.
    pub fn in_memory() -> Self {
        Self {
            store: None,
            url: String::new(),
            drafts: Vec::new(),
        }
    }

    pub fn load(store: Option<PathBuf>, url: &str) -> Self {
        let drafts = store
            .as_deref()
            .and_then(read_store)
            .and_then(|mut all| all.remove(url))
            .unwrap_or_default();
        Self {
            store,
            url: url.to_owned(),
            drafts,
        }
    }

    pub fn default_store() -> Option<PathBuf> {
        let xdg = std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute());
        let home = std::env::var_os("HOME")
            .filter(|home| !home.is_empty())
            .map(|home| Path::new(&home).join(".local/state"));
        Some(xdg.or(home)?.join("corex").join("drafts.json"))
    }

    pub fn get(&self, id: u64) -> Option<&Draft> {
        self.drafts.iter().find(|draft| draft.id == id)
    }

    pub fn add(&mut self, mut draft: Draft) {
        draft.id = self.drafts.iter().map(|draft| draft.id).max().unwrap_or(0) + 1;
        self.drafts.push(draft);
        self.save();
    }

    pub fn edit(&mut self, id: u64, body: String) {
        if let Some(draft) = self.drafts.iter_mut().find(|draft| draft.id == id) {
            draft.body = body;
            self.save();
        }
    }

    pub fn remove(&mut self, id: u64) {
        self.drafts.retain(|draft| draft.id != id);
        self.save();
    }

    // shortcut: two corex windows on one pull request can overwrite each other's drafts; add a lock if that bites.
    fn save(&self) {
        let Some(path) = &self.store else { return };
        let mut all = read_store(path).unwrap_or_default();
        match self.drafts.is_empty() {
            true => all.remove(&self.url),
            false => all.insert(self.url.clone(), self.drafts.clone()),
        };
        if let Ok(text) = serde_json::to_string_pretty(&all) {
            // Drafts left unsaved stay on screen until corex quits.
            let _ = replace_file(path, &text);
        }
    }
}

fn read_store(path: &Path) -> Option<BTreeMap<String, Vec<Draft>>> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

/// What a comment row belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CommentRef {
    /// A review thread, by the index of its first comment.
    Thread(usize),
    Draft(u64),
}

/// A review thread: its first comment and the replies to it, by index.
pub struct Thread {
    pub first: usize,
    pub replies: Vec<usize>,
}

/// Groups comments into threads, in the order their first comments came.
pub fn threads(comments: &[ReviewComment]) -> Vec<Thread> {
    let ids: HashSet<u64> = comments.iter().map(|comment| comment.id).collect();
    let mut threads: Vec<Thread> = Vec::new();
    for (index, comment) in comments.iter().enumerate() {
        match comment.in_reply_to.filter(|id| ids.contains(id)) {
            Some(parent) => {
                if let Some(thread) = threads
                    .iter_mut()
                    .find(|thread| comments[thread.first].id == parent)
                {
                    thread.replies.push(index);
                }
            }
            None => threads.push(Thread {
                first: index,
                replies: Vec::new(),
            }),
        }
    }
    threads
}

/// The lines of a card: the author or draft mark with the body's first lines, and a
/// line for each reply.
pub fn card(
    comments: &[ReviewComment],
    threads: &[Thread],
    drafts: &Drafts,
    reference: CommentRef,
) -> Vec<String> {
    let body_lines = |prefix: &str, body: &str| {
        let lines: Vec<&str> = body
            .lines()
            .filter(|line| !line.trim().is_empty())
            .collect();
        let mut card: Vec<String> = lines
            .iter()
            .take(CARD_LINES)
            .enumerate()
            .map(|(index, line)| match index {
                0 => format!("{prefix}{line}"),
                _ => format!("  {line}"),
            })
            .collect();
        if lines.len() > CARD_LINES
            && let Some(last) = card.last_mut()
        {
            last.push_str(" …");
        }
        card
    };
    match reference {
        CommentRef::Thread(index) => {
            let thread = &threads[index];
            let first = &comments[thread.first];
            let mut card = body_lines(&format!("{}: ", first.author), &first.body);
            for &reply in &thread.replies {
                let reply = &comments[reply];
                let line = reply
                    .body
                    .lines()
                    .find(|line| !line.trim().is_empty())
                    .unwrap_or("");
                card.push(format!("  ↳ {}: {line}", reply.author));
            }
            card
        }
        CommentRef::Draft(id) => drafts
            .get(id)
            .map(|draft| body_lines("✎ draft: ", &draft.body))
            .unwrap_or_default(),
    }
}

/// The lines of a row a comment can sit under: the old side's line number unless the
/// line was added, and the new side's unless it was deleted.
fn anchors(line: &DiffLine, old: bool) -> Option<(bool, u32)> {
    match old {
        true if line.kind != LineKind::Added => line.old.map(|number| (true, number)),
        false if line.kind != LineKind::Deleted => line.new.map(|number| (false, number)),
        _ => None,
    }
}

/// The lines a row shows, by side: both of a unified line, and each half of a split one.
fn row_lines(row: &Row) -> Vec<(bool, u32)> {
    match row {
        Row::Line(code) => [true, false]
            .iter()
            .filter_map(|old| anchors(&code.line, *old))
            .collect(),
        Row::Pair(left, right) => left
            .as_ref()
            .and_then(|code| anchors(&code.line, true))
            .into_iter()
            .chain(right.as_ref().and_then(|code| anchors(&code.line, false)))
            .collect(),
        _ => Vec::new(),
    }
}

/// Puts each thread and draft under the first row of its line, and, in the file tree,
/// drafts whose line is gone under their file's header, as outdated. The item and hunk
/// starts move with their rows.
pub fn attach(
    rows: &mut Rows,
    files: &[ChangedFile],
    comments: &[ReviewComment],
    threads: &[Thread],
    drafts: &Drafts,
    tree: bool,
) {
    if comments.is_empty() && drafts.drafts.is_empty() {
        return;
    }
    let anchored = |path: &str, old_side: bool, line: u32| -> Vec<CommentRef> {
        let threads = threads.iter().enumerate().filter_map(|(index, thread)| {
            let first = &comments[thread.first];
            (first.path == path && first.old_side == old_side && first.line == line)
                .then_some(CommentRef::Thread(index))
        });
        let drafts = drafts.drafts.iter().filter_map(|draft| {
            (draft.path == path && draft.old_side == old_side && draft.line == line)
                .then_some(CommentRef::Draft(draft.id))
        });
        threads.chain(drafts).collect()
    };

    // The lines each file shows, so a draft whose line is gone can be told apart.
    let mut file: Option<usize> = None;
    let mut lines_shown: HashSet<(usize, bool, u32)> = HashSet::new();
    for row in &rows.rows {
        if let Row::File(index) | Row::Card { file: index, .. } = row {
            file = Some(*index);
        }
        if let Some(index) = file {
            lines_shown.extend(
                row_lines(row)
                    .into_iter()
                    .map(|(side, line)| (index, side, line)),
            );
        }
    }

    let old_rows = std::mem::take(&mut rows.rows);
    let mut moved = Vec::with_capacity(old_rows.len());
    let mut placed: HashSet<CommentRef> = HashSet::new();
    let mut file: Option<usize> = None;
    let push_card = |rows: &mut Vec<Row>, reference: CommentRef, outdated: bool| {
        for (index, text) in card(comments, threads, drafts, reference)
            .into_iter()
            .enumerate()
        {
            let text = match (outdated, index) {
                (true, 0) => format!("{text}  (outdated)"),
                _ => text,
            };
            rows.push(Row::Comment { reference, text });
        }
    };
    for row in old_rows {
        moved.push(rows.rows.len());
        if let Row::File(index) | Row::Card { file: index, .. } = &row {
            file = Some(*index);
        }
        let lines = row_lines(&row);
        let header = matches!(row, Row::File(_));
        rows.rows.push(row);
        let Some(index) = file else { continue };
        let path = &files[index].path;
        if header && tree {
            for draft in &drafts.drafts {
                let reference = CommentRef::Draft(draft.id);
                if draft.path == *path
                    && !lines_shown.contains(&(index, draft.old_side, draft.line))
                    && placed.insert(reference)
                {
                    push_card(&mut rows.rows, reference, true);
                }
            }
        }
        for (old_side, line) in lines {
            for reference in anchored(path, old_side, line) {
                if placed.insert(reference) {
                    push_card(&mut rows.rows, reference, false);
                }
            }
        }
    }
    for start in rows
        .item_starts
        .iter_mut()
        .chain(rows.hunk_starts.iter_mut())
    {
        *start = moved.get(*start).copied().unwrap_or(rows.rows.len());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn comment(id: u64, reply: Option<u64>, body: &str) -> ReviewComment {
        ReviewComment {
            id,
            in_reply_to: reply,
            author: format!("user{id}"),
            body: body.into(),
            path: "a.rs".into(),
            line: 1,
            old_side: false,
            start_line: None,
        }
    }

    #[test]
    fn groups_threads_and_cuts_long_bodies() {
        let comments = [
            comment(1, None, "one\n\ntwo\nthree\nfour"),
            comment(2, Some(1), "agreed\nmore"),
            comment(3, Some(99), "a reply to a resolved thread starts its own"),
        ];
        let threads = threads(&comments);
        assert_eq!(threads.len(), 2);
        let card = card(
            &comments,
            &threads,
            &Drafts::in_memory(),
            CommentRef::Thread(0),
        );
        assert_eq!(
            card,
            ["user1: one", "  two", "  three …", "  ↳ user2: agreed"]
        );
    }

    #[test]
    fn drafts_persist_per_pull_request() {
        let directory = tempfile::TempDir::new().unwrap();
        let store = directory.path().join("drafts.json");
        let draft = Draft {
            id: 0,
            path: "a.rs".into(),
            line: 3,
            old_side: false,
            start_line: None,
            body: "Why?".into(),
        };
        let mut one = Drafts::load(Some(store.clone()), "https://github.com/o/r/pull/1");
        one.add(draft.clone());
        one.add(Draft {
            body: "And this?".into(),
            ..draft.clone()
        });
        Drafts::load(Some(store.clone()), "https://github.com/o/r/pull/2").add(draft);
        let mut again = Drafts::load(Some(store.clone()), "https://github.com/o/r/pull/1");
        assert_eq!(
            again
                .drafts
                .iter()
                .map(|draft| draft.id)
                .collect::<Vec<_>>(),
            [1, 2]
        );
        again.edit(2, "Changed".into());
        again.remove(1);
        let last = Drafts::load(Some(store), "https://github.com/o/r/pull/1");
        assert_eq!(last.drafts.len(), 1);
        assert_eq!(last.drafts[0].body, "Changed");
    }
}
