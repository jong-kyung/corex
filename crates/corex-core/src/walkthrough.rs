//! Version 4 narrative walkthroughs: hunk id checks and the normalization that turns
//! an authored or generated document into a review path.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use anyhow::{Result, bail};
use regex::Regex;
use serde_json::Value;

use crate::hunks::{WalkthroughHunk, section_hunks};
use crate::repo::ChangedFile;

const MAX_CHAPTERS: usize = 6;
const MAX_STOPS: usize = 14;
const MAX_HUNKS_PER_GROUP: usize = 14;
const MAX_PROSE_CHARS: usize = 4_000;
const MAX_LISTED_HUNK_IDS: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Bug,
    Wrench,
    Path,
    Flask,
    Beaker,
    Doc,
    Gear,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Importance {
    Critical,
    Normal,
    Context,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Walkthrough {
    pub title: String,
    pub focus: String,
    pub chapters: Vec<Chapter>,
    pub support: Vec<SupportItem>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chapter {
    pub id: String,
    pub title: String,
    pub icon: Icon,
    pub blurb: String,
    pub stops: Vec<Stop>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stop {
    pub group: HunkGroup,
    pub importance: Importance,
    pub prose: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SupportItem {
    pub group: HunkGroup,
    pub reason: String,
    pub note: Option<String>,
}

/// Hunks reviewed together, in the order the walkthrough shows them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HunkGroup {
    pub id: String,
    pub title: Option<String>,
    pub summary: Option<String>,
    pub hunk_ids: Vec<String>,
    pub notes: Vec<HunkNote>,
    pub added: u32,
    pub deleted: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HunkNote {
    pub hunk_id: String,
    pub body: String,
}

/// Every walkthrough hunk of a review in file order, with lookups by id.
struct HunkIndex {
    hunks: Vec<WalkthroughHunk>,
    by_id: HashMap<String, usize>,
    generated: HashSet<String>,
}

impl HunkIndex {
    /// Indexes the hunks of `files`, which `aliases` may also name.
    fn new(files: &[ChangedFile], aliases: &HashMap<String, String>) -> Self {
        let mut index = Self {
            hunks: Vec::new(),
            by_id: HashMap::new(),
            generated: HashSet::new(),
        };
        for file in files {
            for section in &file.sections {
                for hunk in section_hunks(file, section) {
                    if file.generated {
                        index.generated.insert(hunk.id.clone());
                    }
                    index.by_id.insert(hunk.id.clone(), index.hunks.len());
                    index.hunks.push(hunk);
                }
            }
        }
        for (alias, id) in aliases {
            if let Some(&position) = index.by_id.get(id) {
                index.by_id.insert(alias.clone(), position);
            }
        }
        index
    }

    fn get(&self, id: &str) -> Option<&WalkthroughHunk> {
        self.by_id.get(id).map(|&position| &self.hunks[position])
    }
}

/// Fails when the document names a hunk id outside the diff. Normalization would drop
/// those stops silently, so this lists the unknown ids next to the diff's real ids.
pub fn check_hunk_ids(input: &Value, files: &[ChangedFile]) -> Result<()> {
    let index = HunkIndex::new(files, &HashMap::new());
    let stops = items(input.get("chapters"))
        .iter()
        .flat_map(|chapter| items(chapter.get("stops")));
    let groups = stops.chain(items(input.get("support")));
    let mut unresolved: Vec<String> = Vec::new();
    for hunk_id in groups.flat_map(|group| hunk_id_array(group.get("hunkIds"))) {
        if index.get(&hunk_id).is_none() && !unresolved.contains(&hunk_id) {
            unresolved.push(hunk_id);
        }
    }
    if unresolved.is_empty() {
        return Ok(());
    }
    let valid: Vec<String> = index.hunks.iter().map(|hunk| hunk.id.clone()).collect();
    let valid = match valid.is_empty() {
        true => "This diff has no hunks.".to_owned(),
        false => format!("This diff's hunk ids: {}.", list_ids(&valid)),
    };
    bail!("Unresolved hunk ids: {}. {valid}", list_ids(&unresolved))
}

fn list_ids(ids: &[String]) -> String {
    if ids.len() <= MAX_LISTED_HUNK_IDS {
        return ids.join(", ");
    }
    let shown = ids[..MAX_LISTED_HUNK_IDS].join(", ");
    format!("{shown}, and {} more", ids.len() - MAX_LISTED_HUNK_IDS)
}

/// Turns a version 4 document into a walkthrough over `files`, dropping what doesn't
/// resolve and moving every hunk no stop covers into support, as Codiff does.
pub fn normalize(input: &Value, files: &[ChangedFile]) -> Result<Walkthrough> {
    normalize_with_aliases(input, files, &HashMap::new())
}

/// Like [`normalize`], for a generated document whose hunk ids may be the short aliases
/// its prompt used. The result names hunks by their real ids.
pub fn normalize_with_aliases(
    input: &Value,
    files: &[ChangedFile],
    aliases: &HashMap<String, String>,
) -> Result<Walkthrough> {
    if !input.is_object() {
        bail!("Narrative walkthrough is not an object.");
    }
    if is_legacy_v3(input) {
        bail!(
            "Narrative walkthrough uses the legacy v3 anchors[] schema. Regenerate it with the v4 hunkIds[] schema for this diff."
        );
    }

    let index = HunkIndex::new(files, aliases);
    let mut covered: HashSet<String> = HashSet::new();
    let mut item_ids: HashSet<String> = HashSet::new();
    let chapters = normalize_chapters(input, &index, &mut covered, &mut item_ids);
    if chapters.is_empty() {
        bail!("Narrative walkthrough has no chapters with resolvable stops.");
    }
    let mut support = normalize_support(input, &index, &mut covered, &mut item_ids);
    add_unreferenced_support(&mut support, &index, &covered, &mut item_ids);

    Ok(Walkthrough {
        title: clean_text(input.get("title"), "Walkthrough"),
        focus: clean_text(input.get("focus"), "Walk through the change."),
        chapters,
        support,
    })
}

fn is_legacy_v3(input: &Value) -> bool {
    let chapter_has_anchors = items(input.get("chapters"))
        .iter()
        .flat_map(|chapter| items(chapter.get("stops")))
        .any(|stop| stop.get("anchors").is_some_and(Value::is_array));
    let support_has_files = items(input.get("support"))
        .iter()
        .any(|item| item.get("files").is_some_and(Value::is_array));
    input.get("version") == Some(&Value::from(3)) || chapter_has_anchors || support_has_files
}

fn normalize_chapters(
    input: &Value,
    index: &HunkIndex,
    covered: &mut HashSet<String>,
    item_ids: &mut HashSet<String>,
) -> Vec<Chapter> {
    let mut chapters: Vec<Chapter> = Vec::new();
    let mut chapter_ids: HashSet<String> = HashSet::new();
    let mut stop_count = 0;

    for chapter in items(input.get("chapters")) {
        if chapters.len() >= MAX_CHAPTERS || stop_count >= MAX_STOPS {
            break;
        }
        let id = non_empty(one_line(chapter.get("id")))
            .unwrap_or_else(|| format!("chapter-{}", chapters.len() + 1));
        if chapter_ids.contains(&id) {
            continue;
        }

        let mut stops: Vec<Stop> = Vec::new();
        let mut seen_groups: HashSet<Vec<String>> = HashSet::new();
        for stop in items(chapter.get("stops")) {
            if stop_count >= MAX_STOPS {
                break;
            }
            let fallback_id = format!("{id}-stop-{}", stops.len() + 1);
            let Some(group) = normalize_group(stop, fallback_id, index) else {
                continue;
            };
            if item_ids.contains(&group.id)
                || seen_groups.contains(&group.hunk_ids)
                || group
                    .hunk_ids
                    .iter()
                    .any(|hunk_id| covered.contains(hunk_id))
            {
                continue;
            }
            let prose = clean_rich(stop.get("prose"));
            if prose.is_empty() {
                continue;
            }
            let importance = match string(stop.get("importance")) {
                "critical" => Importance::Critical,
                "context" => Importance::Context,
                _ => Importance::Normal,
            };
            item_ids.insert(group.id.clone());
            seen_groups.insert(group.hunk_ids.clone());
            covered.extend(group.hunk_ids.iter().cloned());
            stop_count += 1;
            stops.push(Stop {
                group,
                importance,
                prose,
            });
        }
        if stops.is_empty() {
            continue;
        }

        let icon = match string(chapter.get("icon")) {
            "bug" => Icon::Bug,
            "wrench" => Icon::Wrench,
            "flask" => Icon::Flask,
            "beaker" => Icon::Beaker,
            "doc" => Icon::Doc,
            "gear" => Icon::Gear,
            _ => Icon::Path,
        };
        chapter_ids.insert(id.clone());
        chapters.push(Chapter {
            id,
            title: clean_text(chapter.get("title"), "Chapter"),
            icon,
            blurb: clean_text(chapter.get("blurb"), ""),
            stops,
        });
    }
    chapters
}

fn normalize_support(
    input: &Value,
    index: &HunkIndex,
    covered: &mut HashSet<String>,
    item_ids: &mut HashSet<String>,
) -> Vec<SupportItem> {
    let mut support: Vec<SupportItem> = Vec::new();
    let mut seen_groups: HashSet<Vec<String>> = HashSet::new();
    for item in items(input.get("support")) {
        let fallback_id = format!("support-{}", support.len() + 1);
        let Some(group) = normalize_group(item, fallback_id, index) else {
            continue;
        };
        if item_ids.contains(&group.id)
            || seen_groups.contains(&group.hunk_ids)
            || group
                .hunk_ids
                .iter()
                .any(|hunk_id| covered.contains(hunk_id))
        {
            continue;
        }
        let reason = match group
            .hunk_ids
            .iter()
            .all(|hunk_id| index.generated.contains(hunk_id))
        {
            true => "Generated files".to_owned(),
            false => clean_text(item.get("reason"), "Other changes"),
        };
        item_ids.insert(group.id.clone());
        seen_groups.insert(group.hunk_ids.clone());
        covered.extend(group.hunk_ids.iter().cloned());
        support.push(SupportItem {
            group,
            reason,
            note: non_empty(clean_text(item.get("note"), "")),
        });
    }
    support
}

/// Adds every hunk that no stop or support item covers, grouped by path in file order.
fn add_unreferenced_support(
    support: &mut Vec<SupportItem>,
    index: &HunkIndex,
    covered: &HashSet<String>,
    item_ids: &mut HashSet<String>,
) {
    let mut paths: Vec<&str> = Vec::new();
    let mut by_path: HashMap<&str, Vec<&WalkthroughHunk>> = HashMap::new();
    for hunk in index
        .hunks
        .iter()
        .filter(|hunk| !covered.contains(&hunk.id))
    {
        by_path
            .entry(hunk.path.as_str())
            .or_insert_with(|| {
                paths.push(hunk.path.as_str());
                Vec::new()
            })
            .push(hunk);
    }

    for path in paths {
        for chunk in by_path[path].chunks(MAX_HUNKS_PER_GROUP) {
            let mut counter = support.len() + 1;
            while item_ids.contains(&format!("support-{counter}")) {
                counter += 1;
            }
            let id = format!("support-{counter}");
            item_ids.insert(id.clone());
            let generated = chunk.iter().all(|hunk| index.generated.contains(&hunk.id));
            support.push(SupportItem {
                group: HunkGroup {
                    id,
                    title: Some(path.to_owned()),
                    summary: None,
                    hunk_ids: chunk.iter().map(|hunk| hunk.id.clone()).collect(),
                    notes: Vec::new(),
                    added: chunk.iter().map(|hunk| hunk.added).sum(),
                    deleted: chunk.iter().map(|hunk| hunk.deleted).sum(),
                },
                reason: if generated {
                    "Generated files"
                } else {
                    "Other changes"
                }
                .to_owned(),
                note: None,
            });
        }
    }
}

/// Reads the shared fields of a stop or support item. Returns `None` when any hunk id
/// doesn't resolve, or when there are none or too many.
fn normalize_group(item: &Value, fallback_id: String, index: &HunkIndex) -> Option<HunkGroup> {
    let id = non_empty(one_line(item.get("id"))).unwrap_or(fallback_id);
    let hunk_ids = hunk_id_array(item.get("hunkIds"));
    if hunk_ids.is_empty() || hunk_ids.len() > MAX_HUNKS_PER_GROUP {
        return None;
    }
    let hunks: Vec<&WalkthroughHunk> = hunk_ids
        .iter()
        .map(|hunk_id| index.get(hunk_id))
        .collect::<Option<_>>()?;
    let hunk_ids: Vec<String> = hunks.iter().map(|hunk| hunk.id.clone()).collect();

    let mut notes: Vec<HunkNote> = Vec::new();
    for note in items(item.get("notes")) {
        let requested = read_hunk_id(note.get("hunkId"));
        let hunk_id = index
            .get(&requested)
            .map_or(requested, |hunk| hunk.id.clone());
        let body = clean_text(note.get("body"), "");
        let noted = notes.iter().any(|existing| existing.hunk_id == hunk_id);
        if !body.is_empty() && hunk_ids.contains(&hunk_id) && !noted {
            notes.push(HunkNote { hunk_id, body });
        }
    }

    Some(HunkGroup {
        id,
        title: non_empty(clean_text(item.get("title"), "")),
        summary: non_empty(clean_text(item.get("summary"), "")),
        added: hunks.iter().map(|hunk| hunk.added).sum(),
        deleted: hunks.iter().map(|hunk| hunk.deleted).sum(),
        hunk_ids,
        notes,
    })
}

fn items(value: Option<&Value>) -> &[Value] {
    value
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
}

fn string(value: Option<&Value>) -> &str {
    value.and_then(Value::as_str).unwrap_or_default()
}

fn non_empty(text: String) -> Option<String> {
    (!text.is_empty()).then_some(text)
}

/// Collapses whitespace runs into single spaces and trims.
fn one_line(value: Option<&Value>) -> String {
    string(value)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// One-line text without a trailing `...[truncated]` marker, or `fallback` when empty.
fn clean_text(value: Option<&Value>, fallback: &str) -> String {
    let text = one_line(value);
    let text = if text.is_empty() { fallback } else { &text };
    static TRUNCATED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\s*\.{3}\[truncated\]$").unwrap());
    TRUNCATED.replace(text, "").into_owned()
}

/// Multi-line prose, trimmed and capped at [`MAX_PROSE_CHARS`] characters.
fn clean_rich(value: Option<&Value>) -> String {
    let text = string(value).trim();
    match text.char_indices().nth(MAX_PROSE_CHARS) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

/// A trimmed hunk id. Whitespace inside stays because it is part of the file path.
fn read_hunk_id(value: Option<&Value>) -> String {
    string(value).trim().to_owned()
}

/// Hunk ids in order, without empty entries or duplicates.
fn hunk_id_array(value: Option<&Value>) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    for item in items(value) {
        let id = read_hunk_id(Some(item));
        if !id.is_empty() && !ids.contains(&id) {
            ids.push(id);
        }
    }
    ids
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn cleans_text_like_codiff() {
        let value = json!("  two\n  lines\tand   spaces ...[TRUNCATED]");
        assert_eq!(clean_text(Some(&value), ""), "two lines and spaces");
        assert_eq!(clean_text(Some(&json!(42)), "Chapter"), "Chapter");
        assert_eq!(
            clean_rich(Some(&json!(format!("  {}  ", "a".repeat(4_001)))))
                .chars()
                .count(),
            4_001
        );
        assert_eq!(
            hunk_id_array(Some(&json!([" a ", "a", 3, "", "a  b.txt:unstaged:h1"]))),
            ["a", "a  b.txt:unstaged:h1"]
        );
    }
}
