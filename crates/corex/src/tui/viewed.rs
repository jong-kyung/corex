//! Viewed marks, kept per repository in `$XDG_STATE_HOME/corex/viewed.json`. A mark
//! stores the file's fingerprint, so it lapses on its own once the file's diff changes.
//! Whole files are marked from the tree, and walkthrough cards mark their hunks; a file
//! whose hunks are all marked counts as viewed, as in Codiff.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use corex_core::hunks::section_hunks;

use super::store;
use corex_core::repo::ChangedFile;

/// A fingerprint of everything the review shows for a file. FNV-1a is used because the
/// value is stored on disk and must not change between builds.
pub fn fingerprint(file: &ChangedFile) -> String {
    let mut parts = vec![
        file.old_path.clone().unwrap_or_default(),
        format!("{:?}", file.status),
    ];
    for section in &file.sections {
        parts.push(section.id.clone());
        parts.push(format!("{:?}", section.load_state));
        parts.push(section.summary.clone().unwrap_or_default());
        parts.push(section.identity.clone().unwrap_or_default());
        parts.push(section.patch.clone());
    }
    hash(&parts)
}

/// The FNV-1a hash of `parts`, each ended by a zero byte, in hex. It is the same in
/// every build, so it can name things on disk.
pub fn hash(parts: &[String]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for part in parts {
        for byte in part.as_bytes().iter().chain(&[0]) {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    format!("{hash:016x}")
}

fn file_key(file: &ChangedFile) -> String {
    format!("file:{}", file.path)
}

fn hunk_key(hunk_id: &str) -> String {
    format!("hunk:{hunk_id}")
}

/// Every walkthrough hunk id of a file, in order.
pub fn hunk_ids(file: &ChangedFile) -> Vec<String> {
    file.sections
        .iter()
        .flat_map(|section| section_hunks(file, section))
        .map(|hunk| hunk.id)
        .collect()
}

/// A file's own marks, of the whole file or of its hunks, by key.
pub type FileMarks = BTreeMap<String, String>;

/// A file whose whole-file mark the reviewer flipped, with its marks before and after.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub path: String,
    pub viewed: bool,
    pub before: FileMarks,
    pub after: FileMarks,
}

#[derive(Clone)]
pub struct Viewed {
    /// Where marks are saved, or `None` to keep them in memory only.
    store: Option<PathBuf>,
    root: String,
    /// Mark keys mapped to the fingerprint of the file they were made on.
    marks: HashMap<String, String>,
    /// Why the marks couldn't be read or saved, the last time it failed.
    pub problem: Option<String>,
}

impl Viewed {
    /// Marks kept in memory only.
    pub fn in_memory() -> Self {
        Self {
            store: None,
            root: String::new(),
            marks: HashMap::new(),
            problem: None,
        }
    }

    /// Loads the marks of the repository at `root` from `store`. A missing file starts
    /// with no marks, and so does one that can't be read, which is then left alone.
    pub fn load(store: Option<PathBuf>, root: &Path) -> Self {
        let root = root.to_string_lossy().into_owned();
        let read = store.as_deref().map(store::read::<AllMarks>).transpose();
        let (marks, problem) = match read {
            Ok(all) => (
                all.and_then(|mut all| all.remove(&root))
                    .unwrap_or_default()
                    .into_iter()
                    .collect(),
                None,
            ),
            Err(problem) => (HashMap::new(), Some(problem)),
        };
        Self {
            store,
            root,
            marks,
            problem,
        }
    }

    /// Where viewed marks are saved: `$XDG_STATE_HOME/corex`, or `~/.local/state/corex`.
    pub fn default_store() -> Option<PathBuf> {
        let xdg = std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute());
        let home = std::env::var_os("HOME")
            .filter(|home| !home.is_empty())
            .map(|home| Path::new(&home).join(".local/state"));
        Some(xdg.or(home)?.join("corex").join("viewed.json"))
    }

    fn marked(&self, key: &str, fingerprint: &str) -> bool {
        self.marks
            .get(key)
            .is_some_and(|marked| marked == fingerprint)
    }

    /// Whether the whole file is viewed, directly or through all of its hunks.
    pub fn file(&self, file: &ChangedFile, fingerprint: &str) -> bool {
        let hunks = hunk_ids(file);
        self.marked(&file_key(file), fingerprint)
            || (!hunks.is_empty()
                && hunks
                    .iter()
                    .all(|id| self.marked(&hunk_key(id), fingerprint)))
    }

    /// Whether these hunks of the file are viewed.
    pub fn hunks(&self, file: &ChangedFile, fingerprint: &str, ids: &[String]) -> bool {
        self.marked(&file_key(file), fingerprint)
            || (!ids.is_empty() && ids.iter().all(|id| self.marked(&hunk_key(id), fingerprint)))
    }

    /// Marks or unmarks a whole file, replacing any marks on its hunks.
    /// The file's own marks, which [`Viewed::put_file_marks`] can bring back.
    pub fn file_marks(&self, file: &ChangedFile) -> FileMarks {
        std::iter::once(file_key(file))
            .chain(hunk_ids(file).iter().map(|id| hunk_key(id)))
            .filter_map(|key| self.marks.get(&key).map(|value| (key, value.clone())))
            .collect()
    }

    /// Replaces the file's own marks with `marks`.
    pub fn put_file_marks(&mut self, file: &ChangedFile, marks: &FileMarks) {
        let before = self.marks.clone();
        self.marks.remove(&file_key(file));
        for id in hunk_ids(file) {
            self.marks.remove(&hunk_key(&id));
        }
        self.marks.extend(
            marks
                .iter()
                .map(|(key, value)| (key.clone(), value.clone())),
        );
        self.save(&before);
    }

    /// Marks or unmarks the whole file, as GitHub has it.
    pub fn set_file(&mut self, file: &ChangedFile, fingerprint: &str, viewed: bool) {
        if self.file(file, fingerprint) != viewed {
            self.toggle_file(file, fingerprint);
        }
    }

    pub fn toggle_file(&mut self, file: &ChangedFile, fingerprint: &str) {
        let before = self.marks.clone();
        let viewed = self.file(file, fingerprint);
        for id in hunk_ids(file) {
            self.marks.remove(&hunk_key(&id));
        }
        match viewed {
            true => self.marks.remove(&file_key(file)),
            false => self.marks.insert(file_key(file), fingerprint.to_owned()),
        };
        self.save(&before);
    }

    /// Marks or unmarks some hunks of a file. A file mark splits into hunk marks first,
    /// so unmarking one card keeps the others, and marks merge back into a file mark
    /// once every hunk is marked.
    pub fn toggle_hunks(&mut self, file: &ChangedFile, fingerprint: &str, ids: &[String]) {
        let before = self.marks.clone();
        let viewed = self.hunks(file, fingerprint, ids);
        let all = hunk_ids(file);
        if self
            .marks
            .remove(&file_key(file))
            .is_some_and(|marked| marked == fingerprint)
        {
            for id in &all {
                self.marks.insert(hunk_key(id), fingerprint.to_owned());
            }
        }
        for id in ids {
            match viewed {
                true => self.marks.remove(&hunk_key(id)),
                false => self.marks.insert(hunk_key(id), fingerprint.to_owned()),
            };
        }
        if !all.is_empty() && all.iter().all(|id| self.marked(&hunk_key(id), fingerprint)) {
            for id in &all {
                self.marks.remove(&hunk_key(id));
            }
            self.marks.insert(file_key(file), fingerprint.to_owned());
        }
        self.save(&before);
    }

    /// Saves the marks that changed since `before` to the repository's marks as the
    /// file has them now, so the marks another corex saved stay. Viewed marks are a
    /// convenience, so a failed save only loses them for later runs.
    fn save(&mut self, before: &HashMap<String, String>) {
        let Some(path) = &self.store else { return };
        let changed: Vec<(&String, Option<&String>)> = before
            .keys()
            .chain(self.marks.keys())
            .filter(|key| before.get(*key) != self.marks.get(*key))
            .map(|key| (key, self.marks.get(key)))
            .collect();
        let root = &self.root;
        let saved = store::update(path, |all: &mut AllMarks| {
            let marks = all.entry(root.clone()).or_default();
            for (key, value) in changed {
                match value {
                    Some(value) => marks.insert(key.clone(), value.clone()),
                    None => marks.remove(key),
                };
            }
            if marks.is_empty() {
                all.remove(root);
            }
        });
        self.problem = saved.err();
    }
}

/// Every repository's marks, by its root, as the file keeps them.
type AllMarks = BTreeMap<String, BTreeMap<String, String>>;

/// The viewed state of a review, worked out from the marks for drawing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Marks {
    pub files: Vec<bool>,
    hunks: HashSet<String>,
}

impl Marks {
    pub fn new(viewed: &Viewed, files: &[ChangedFile], fingerprints: &[String]) -> Self {
        let mut marks = Self::default();
        for (file, fingerprint) in files.iter().zip(fingerprints) {
            let whole = viewed.file(file, fingerprint);
            marks.files.push(whole);
            for id in hunk_ids(file) {
                if whole || viewed.marked(&hunk_key(&id), fingerprint) {
                    marks.hunks.insert(id);
                }
            }
        }
        marks
    }

    pub fn hunks(&self, ids: &[String]) -> bool {
        !ids.is_empty() && ids.iter().all(|id| self.hunks.contains(id))
    }
}

#[cfg(test)]
mod tests {
    use corex_core::repo::{FileStatus, LoadState, Section, SectionKind};

    use super::*;

    fn file(patch: &str) -> ChangedFile {
        let section = Section {
            id: "a.rs:unstaged".into(),
            kind: SectionKind::Unstaged,
            patch: patch.into(),
            binary: false,
            load_state: LoadState::Ready,
            summary: None,
            identity: None,
        };
        ChangedFile {
            path: "a.rs".into(),
            old_path: None,
            status: FileStatus::Modified,
            generated: false,
            sections: vec![section],
        }
    }

    const TWO_HUNKS: &str = "@@ -1 +1 @@\n-a\n+b\n@@ -9 +9 @@\n-c\n+d\n";

    #[test]
    fn hunk_marks_merge_into_and_split_from_a_file_mark() {
        let file = file(TWO_HUNKS);
        let fingerprint = fingerprint(&file);
        let (first, second) = (
            vec!["a.rs:unstaged:h1".to_owned()],
            vec!["a.rs:unstaged:h2".to_owned()],
        );
        let mut viewed = Viewed::in_memory();

        viewed.toggle_hunks(&file, &fingerprint, &first);
        assert!(viewed.hunks(&file, &fingerprint, &first) && !viewed.file(&file, &fingerprint));
        viewed.toggle_hunks(&file, &fingerprint, &second);
        assert!(
            viewed.file(&file, &fingerprint),
            "all hunks make the file viewed"
        );
        assert_eq!(viewed.marks.len(), 1, "they merge into one file mark");

        viewed.toggle_hunks(&file, &fingerprint, &first);
        assert!(
            !viewed.file(&file, &fingerprint) && viewed.hunks(&file, &fingerprint, &second),
            "the other hunk stays"
        );
        viewed.toggle_file(&file, &fingerprint);
        assert!(viewed.file(&file, &fingerprint));
        viewed.toggle_file(&file, &fingerprint);
        assert!(viewed.marks.is_empty());
    }

    #[test]
    fn marks_lapse_when_the_diff_changes() {
        let mut viewed = Viewed::in_memory();
        let before = file(TWO_HUNKS);
        viewed.toggle_file(&before, &fingerprint(&before));
        let after = file("@@ -1 +1 @@\n-a\n+changed\n");
        assert!(!viewed.file(&after, &fingerprint(&after)));
        assert_eq!(
            fingerprint(&before),
            fingerprint(&file(TWO_HUNKS)),
            "fingerprints are stable"
        );
    }

    #[test]
    fn binary_marks_lapse_when_only_the_content_identity_changes() {
        let binary = |identity: &str| {
            let mut file = file("");
            file.sections[0].binary = true;
            file.sections[0].load_state = LoadState::Binary;
            file.sections[0].identity = Some(identity.to_owned());
            file
        };
        let mut viewed = Viewed::in_memory();
        let before = binary("index 1111111..2222222");
        viewed.toggle_file(&before, &fingerprint(&before));
        let after = binary("index 1111111..3333333");
        assert!(viewed.file(&before, &fingerprint(&before)));
        assert!(!viewed.file(&after, &fingerprint(&after)));
    }

    #[test]
    fn marks_persist_per_repository() {
        let directory = tempfile::TempDir::new().unwrap();
        let store = directory.path().join("state/viewed.json");
        let file = file(TWO_HUNKS);
        let fingerprint = fingerprint(&file);

        Viewed::load(Some(store.clone()), Path::new("/repo/one")).toggle_file(&file, &fingerprint);
        Viewed::load(Some(store.clone()), Path::new("/repo/two")).toggle_file(&file, &fingerprint);
        assert!(
            Viewed::load(Some(store.clone()), Path::new("/repo/one")).file(&file, &fingerprint)
        );
        assert!(!Viewed::load(Some(store), Path::new("/repo/three")).file(&file, &fingerprint));
    }

    #[test]
    fn saving_keeps_clear_of_another_writers_temporary_file() {
        let directory = tempfile::TempDir::new().unwrap();
        let store = directory.path().join("viewed.json");
        // What another corex would write through, in the way.
        std::fs::create_dir(directory.path().join("viewed.json.tmp")).unwrap();
        let file = file(TWO_HUNKS);
        let fingerprint = fingerprint(&file);
        Viewed::load(Some(store.clone()), Path::new("/repo")).toggle_file(&file, &fingerprint);
        assert!(Viewed::load(Some(store), Path::new("/repo")).file(&file, &fingerprint));
    }

    #[test]
    fn two_corex_on_one_repository_keep_each_others_marks() {
        let directory = tempfile::TempDir::new().unwrap();
        let store = directory.path().join("viewed.json");
        let (a, mut b) = (file(TWO_HUNKS), file(TWO_HUNKS));
        b.path = "b.rs".into();
        let root = Path::new("/repo");
        // Both open before either writes.
        let mut one = Viewed::load(Some(store.clone()), root);
        let mut two = Viewed::load(Some(store.clone()), root);
        one.toggle_file(&a, &fingerprint(&a));
        two.toggle_file(&b, &fingerprint(&b));
        let again = Viewed::load(Some(store.clone()), root);
        assert!(again.file(&a, &fingerprint(&a)) && again.file(&b, &fingerprint(&b)));

        one.toggle_file(&a, &fingerprint(&a));
        let again = Viewed::load(Some(store), root);
        assert!(!again.file(&a, &fingerprint(&a)) && again.file(&b, &fingerprint(&b)));
    }

    #[test]
    fn an_unreadable_marks_file_is_left_alone() {
        let directory = tempfile::TempDir::new().unwrap();
        let store = directory.path().join("viewed.json");
        std::fs::write(&store, "[1, 2").unwrap();
        let file = file(TWO_HUNKS);
        let mut viewed = Viewed::load(Some(store.clone()), Path::new("/repo"));
        assert!(viewed.problem.is_some());
        viewed.toggle_file(&file, &fingerprint(&file));
        assert!(
            viewed.file(&file, &fingerprint(&file)),
            "the mark stays until corex quits"
        );
        assert_eq!(std::fs::read_to_string(&store).unwrap(), "[1, 2");
    }
}
