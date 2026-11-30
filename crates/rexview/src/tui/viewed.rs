//! Viewed marks, kept per repository in `$XDG_STATE_HOME/rexview/viewed.json`. A mark
//! stores the file's fingerprint, so it lapses on its own once the file's diff changes.
//! Whole files are marked from the tree, and walkthrough cards mark their hunks; a file
//! whose hunks are all marked counts as viewed, as in Codiff.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use rexview_core::hunks::section_hunks;

use super::store;
use rexview_core::repo::ChangedFile;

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
    marks: BTreeMap<String, String>,
    /// Why the marks couldn't be read or saved, the last time it failed.
    pub problem: Option<String>,
    /// Marks not saved yet, which go with the next save that works.
    pending: Vec<Mark>,
}

/// A change of marks, made to the marks as they are where it is made: in this rexview,
/// and then in the file, which another rexview may have changed meanwhile.
#[derive(Clone)]
enum Mark {
    /// A whole file viewed or not, with the keys of its hunks, whose marks go.
    File {
        file: String,
        hunks: Vec<String>,
        fingerprint: String,
        viewed: bool,
    },
    /// Some hunks of a file viewed or not, given by key.
    Hunks {
        file: String,
        all: Vec<String>,
        hunks: Vec<String>,
        fingerprint: String,
        viewed: bool,
    },
    /// A file's own marks put back as they were.
    Put {
        file: String,
        hunks: Vec<String>,
        marks: FileMarks,
    },
}

impl Mark {
    fn apply(&self, marks: &mut BTreeMap<String, String>) {
        let marked = |marks: &BTreeMap<String, String>, key: &str, fingerprint: &str| {
            marks.get(key).is_some_and(|marked| marked == fingerprint)
        };
        match self {
            Mark::File {
                file,
                hunks,
                fingerprint,
                viewed,
            } => {
                for hunk in hunks {
                    marks.remove(hunk);
                }
                match viewed {
                    true => marks.insert(file.clone(), fingerprint.clone()),
                    false => marks.remove(file),
                };
            }
            // A file mark splits into hunk marks first, so unmarking one card keeps the
            // others, and marks merge back into a file mark once every hunk is marked.
            Mark::Hunks {
                file,
                all,
                hunks,
                fingerprint,
                viewed,
            } => {
                if marks
                    .remove(file)
                    .is_some_and(|marked| marked == *fingerprint)
                {
                    for hunk in all {
                        marks.insert(hunk.clone(), fingerprint.clone());
                    }
                }
                for hunk in hunks {
                    match viewed {
                        true => marks.insert(hunk.clone(), fingerprint.clone()),
                        false => marks.remove(hunk),
                    };
                }
                if !all.is_empty() && all.iter().all(|hunk| marked(marks, hunk, fingerprint)) {
                    for hunk in all {
                        marks.remove(hunk);
                    }
                    marks.insert(file.clone(), fingerprint.clone());
                }
            }
            Mark::Put {
                file,
                hunks,
                marks: put,
            } => {
                marks.remove(file);
                for hunk in hunks {
                    marks.remove(hunk);
                }
                marks.extend(put.iter().map(|(key, value)| (key.clone(), value.clone())));
            }
        }
    }
}

impl Viewed {
    /// Marks kept in memory only.
    pub fn in_memory() -> Self {
        Self {
            store: None,
            root: String::new(),
            marks: BTreeMap::new(),
            problem: None,
            pending: Vec::new(),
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
                    .unwrap_or_default(),
                None,
            ),
            Err(problem) => (BTreeMap::new(), Some(problem)),
        };
        Self {
            store,
            root,
            marks,
            problem,
            pending: Vec::new(),
        }
    }

    /// Where viewed marks are saved: `$XDG_STATE_HOME/rexview`, or `~/.local/state/rexview`.
    pub fn default_store() -> Option<PathBuf> {
        let xdg = std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute());
        let home = std::env::var_os("HOME")
            .filter(|home| !home.is_empty())
            .map(|home| Path::new(&home).join(".local/state"));
        Some(xdg.or(home)?.join("rexview").join("viewed.json"))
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

    /// The file's own marks, which [`Viewed::put_file_marks`] can bring back.
    pub fn file_marks(&self, file: &ChangedFile) -> FileMarks {
        std::iter::once(file_key(file))
            .chain(hunk_ids(file).iter().map(|id| hunk_key(id)))
            .filter_map(|key| self.marks.get(&key).map(|value| (key, value.clone())))
            .collect()
    }

    /// Replaces the file's own marks with `marks`.
    pub fn put_file_marks(&mut self, file: &ChangedFile, marks: &FileMarks) {
        self.mark(Mark::Put {
            file: file_key(file),
            hunks: hunk_ids(file).iter().map(|id| hunk_key(id)).collect(),
            marks: marks.clone(),
        });
    }

    /// Marks or unmarks the whole file, as GitHub has it.
    pub fn set_file(&mut self, file: &ChangedFile, fingerprint: &str, viewed: bool) {
        if self.file(file, fingerprint) != viewed {
            self.toggle_file(file, fingerprint);
        }
    }

    pub fn toggle_file(&mut self, file: &ChangedFile, fingerprint: &str) {
        let viewed = !self.file(file, fingerprint);
        self.mark(Mark::File {
            file: file_key(file),
            hunks: hunk_ids(file).iter().map(|id| hunk_key(id)).collect(),
            fingerprint: fingerprint.to_owned(),
            viewed,
        });
    }

    /// Marks or unmarks some hunks of a file.
    pub fn toggle_hunks(&mut self, file: &ChangedFile, fingerprint: &str, ids: &[String]) {
        let viewed = !self.hunks(file, fingerprint, ids);
        self.mark(Mark::Hunks {
            file: file_key(file),
            all: hunk_ids(file).iter().map(|id| hunk_key(id)).collect(),
            hunks: ids.iter().map(|id| hunk_key(id)).collect(),
            fingerprint: fingerprint.to_owned(),
            viewed,
        });
    }

    /// Makes `mark` here, and then, with any that failed before, to the repository's
    /// marks as the file has them now, so the marks another rexview saved stay. This rexview
    /// keeps its own marks rather than taking the file's, which another review of the
    /// repository may have marked against other fingerprints, and whose changes would
    /// then reach GitHub as if the reviewer had made them. Viewed marks are a
    /// convenience, so marks that can't be saved only wait for the next save, and are
    /// lost for later runs if none works.
    fn mark(&mut self, mark: Mark) {
        mark.apply(&mut self.marks);
        let Some(path) = &self.store else { return };
        self.pending.push(mark);
        let (root, pending) = (&self.root, &self.pending);
        let saved = store::update(path, |all: &mut AllMarks| {
            let marks = all.entry(root.clone()).or_default();
            for mark in pending {
                mark.apply(marks);
            }
            if marks.is_empty() {
                all.remove(root);
            }
        });
        match saved {
            Ok(()) => {
                self.pending.clear();
                self.problem = None;
            }
            Err(problem) => self.problem = Some(problem),
        }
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
    /// The marks of `files`, whose fingerprints and walkthrough hunk ids, worked out once
    /// for the review, are given alongside.
    pub fn new(
        viewed: &Viewed,
        files: &[ChangedFile],
        fingerprints: &[String],
        hunk_ids: &[Vec<String>],
    ) -> Self {
        let mut marks = Self::default();
        for ((file, fingerprint), ids) in files.iter().zip(fingerprints).zip(hunk_ids) {
            let whole = viewed.file(file, fingerprint);
            marks.files.push(whole);
            for id in ids.iter().cloned() {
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

/// Whether the reviewer folded or unfolded each file and card, by path and a card's
/// hunks, which are none for a whole file. One the reviewer left alone is folded when it
/// is viewed. As in Codiff, folds live only as long as rexview, marking a file or card
/// lets its fold go, and so does a change to the file.
#[derive(Debug, Clone, Default)]
pub struct Folds(HashMap<(String, Vec<String>), bool>);

impl Folds {
    pub fn folded(&self, path: &str, hunks: &[String], viewed: bool) -> bool {
        self.0
            .iter()
            .find(|((at, ids), _)| at == path && ids.as_slice() == hunks)
            .map_or(viewed, |(_, folded)| *folded)
    }

    pub fn toggle(&mut self, path: &str, hunks: &[String], viewed: bool) {
        let folded = self.folded(path, hunks, viewed);
        self.0.insert((path.to_owned(), hunks.to_vec()), !folded);
    }

    /// Lets a fold go, so the file or card folds as its viewed mark says.
    pub fn clear(&mut self, path: &str, hunks: &[String]) {
        self.0
            .retain(|(at, ids), _| !(at == path && ids.as_slice() == hunks));
    }

    /// Keeps the folds of the files `keep` accepts by path.
    pub fn retain(&mut self, keep: impl Fn(&str) -> bool) {
        self.0.retain(|(path, _), _| keep(path));
    }
}

#[cfg(test)]
mod tests {
    use rexview_core::repo::{FileStatus, LoadState, Section, SectionKind};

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
        // What another rexview would write through, in the way.
        std::fs::create_dir(directory.path().join("viewed.json.tmp")).unwrap();
        let file = file(TWO_HUNKS);
        let fingerprint = fingerprint(&file);
        Viewed::load(Some(store.clone()), Path::new("/repo")).toggle_file(&file, &fingerprint);
        assert!(Viewed::load(Some(store), Path::new("/repo")).file(&file, &fingerprint));
    }

    #[test]
    fn two_rexview_on_one_repository_keep_each_others_marks() {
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
            "the mark stays until rexview quits"
        );
        assert_eq!(std::fs::read_to_string(&store).unwrap(), "[1, 2");
    }

    #[test]
    fn two_rexview_unmarking_both_hunks_of_a_viewed_file_leave_none() {
        let directory = tempfile::TempDir::new().unwrap();
        let store = directory.path().join("viewed.json");
        let file = file(TWO_HUNKS);
        let print = fingerprint(&file);
        let ids = hunk_ids(&file);
        let root = Path::new("/repo");
        Viewed::load(Some(store.clone()), root).toggle_file(&file, &print);
        // Both open with the whole file viewed, and each unmarks one hunk.
        let mut one = Viewed::load(Some(store.clone()), root);
        let mut two = Viewed::load(Some(store.clone()), root);
        one.toggle_hunks(&file, &print, &ids[..1]);
        two.toggle_hunks(&file, &print, &ids[1..]);
        let again = Viewed::load(Some(store), root);
        assert!(!again.hunks(&file, &print, &ids[..1]));
        assert!(!again.hunks(&file, &print, &ids[1..]));
    }

    #[test]
    fn marks_that_failed_to_save_go_with_the_next_save() {
        use std::os::unix::fs::PermissionsExt;
        let directory = tempfile::TempDir::new().unwrap();
        let store = directory.path().join("viewed.json");
        let (a, mut b) = (file(TWO_HUNKS), file(TWO_HUNKS));
        b.path = "b.rs".into();
        let mut viewed = Viewed::load(Some(store.clone()), Path::new("/repo"));
        let mode = |mode| std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(directory.path(), mode(0o500)).unwrap();
        viewed.toggle_file(&a, &fingerprint(&a));
        assert!(viewed.problem.is_some());
        std::fs::set_permissions(directory.path(), mode(0o700)).unwrap();
        viewed.toggle_file(&b, &fingerprint(&b));
        assert!(viewed.problem.is_none());
        let again = Viewed::load(Some(store), Path::new("/repo"));
        assert!(again.file(&a, &fingerprint(&a)) && again.file(&b, &fingerprint(&b)));
    }

    #[test]
    fn marks_another_rexview_saves_dont_change_what_this_one_shows() {
        let directory = tempfile::TempDir::new().unwrap();
        let store = directory.path().join("viewed.json");
        let root = Path::new("/repo");
        // Two pull requests change the shared file differently, so its fingerprints differ.
        let shared = file(TWO_HUNKS);
        let mut other = file(TWO_HUNKS);
        other.path = "other.rs".into();
        let (mine, theirs) = ("fingerprint of mine", "fingerprint of theirs");
        let mut one = Viewed::load(Some(store.clone()), root);
        let mut two = Viewed::load(Some(store.clone()), root);
        one.toggle_file(&shared, mine);
        two.toggle_file(&shared, theirs);
        // Saving an unrelated mark leaves the shared file as this rexview marked it.
        one.toggle_file(&other, &fingerprint(&other));
        assert!(one.file(&shared, mine));
    }
}
