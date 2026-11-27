use super::*;

#[test]
fn parses_renames_conflicts_and_partial_staging() {
    let raw = "R  new.rs\0old.rs\0MM both.rs\0UU conflict.rs\0DD gone.rs\0 D removed.rs\0";
    let items = parse_status(raw);
    let summary: Vec<_> = items
        .iter()
        .map(|item| {
            (
                item.path.as_str(),
                item.old_path.as_deref(),
                item.status,
                item.staged,
                item.unstaged,
                item.conflict_stage,
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            (
                "new.rs",
                Some("old.rs"),
                Some(FileStatus::Renamed),
                true,
                false,
                None
            ),
            (
                "both.rs",
                None,
                Some(FileStatus::Modified),
                true,
                true,
                None
            ),
            (
                "conflict.rs",
                None,
                Some(FileStatus::Conflicted),
                false,
                true,
                Some(2)
            ),
            (
                "gone.rs",
                None,
                Some(FileStatus::Conflicted),
                false,
                true,
                Some(1)
            ),
            (
                "removed.rs",
                None,
                Some(FileStatus::Deleted),
                false,
                true,
                None
            ),
        ]
    );
}

#[test]
fn builds_new_file_patches_like_codiff() {
    assert_eq!(
        create_patch_for_new_file("a.txt", "one\ntwo\n"),
        "diff --git a/a.txt b/a.txt\nnew file mode 100644\nindex 0000000..0000000\n--- /dev/null\n+++ b/a.txt\n@@ -0,0 +1,2 @@\n+one\n+two\n"
    );
    assert!(
        create_patch_for_new_file("a.txt", "x")
            .ends_with("@@ -0,0 +1,1 @@\n+x\n\\ No newline at end of file\n")
    );
    assert!(create_patch_for_new_file("n.txt", "\n").ends_with("@@ -0,0 +1,1 @@\n+\n"));
    assert!(
        create_patch_for_new_file("e.txt", "")
            .ends_with("@@ -0,0 +1,0 @@\n\\ No newline at end of file\n")
    );
}
