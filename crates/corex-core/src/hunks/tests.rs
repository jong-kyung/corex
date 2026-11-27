use super::*;

#[test]
fn parses_hunk_headers_with_default_counts() {
    assert_eq!(
        parse_hunk_header("@@ -3 +4,2 @@ fn main()"),
        Some(HunkRange {
            deletion_start: 3,
            deletion_count: 1,
            addition_start: 4,
            addition_count: 2
        })
    );
    assert_eq!(parse_hunk_header("@@@ -1,2 -1,2 +1,3 @@@"), None);
}

#[test]
fn counts_lines_per_hunk() {
    let patch = "diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1,2 +1,2 @@\n-a\n+b\n c\n@@ -9 +9,2 @@\n x\n+y\n";
    let hunks = extract_patch_hunks(patch);
    assert_eq!(hunks.len(), 2);
    assert_eq!((hunks[0].added, hunks[0].deleted), (1, 1));
    assert_eq!((hunks[1].added, hunks[1].deleted), (1, 0));
    assert_eq!(hunks[1].patch, "@@ -9 +9,2 @@\n x\n+y\n");
}

#[test]
fn numbers_hunk_lines() {
    let hunk =
        &extract_patch_hunks("@@ -3,3 +3,3 @@\n a\n-b\n+B\n c\n\\ No newline at end of file\n")[0];
    let numbers: Vec<_> = hunk
        .lines()
        .iter()
        .map(|line| (line.kind, line.old, line.new, line.text.clone()))
        .collect();
    assert_eq!(
        numbers,
        [
            (LineKind::Context, Some(3), Some(3), "a".into()),
            (LineKind::Deleted, Some(4), None, "b".into()),
            (LineKind::Added, None, Some(4), "B".into()),
            (LineKind::Context, Some(5), Some(5), "c".into()),
        ]
    );
    let added = &extract_patch_hunks("@@ -0,0 +1,2 @@\n+x\n+y\n")[0];
    assert_eq!(added.lines()[0].new, Some(1));
    assert_eq!((added.range.old_start(), added.range.old_end()), (1, 1));
}

#[test]
fn ends_hunks_at_the_next_file_block() {
    let patch = "diff --git a/f b/f\ndeleted file mode 100644\n--- a/f\n+++ /dev/null\n@@ -1,2 +0,0 @@\n-a\n-b\ndiff --git a/f b/f\nnew file mode 120000\n--- /dev/null\n+++ b/f\n@@ -0,0 +1 @@\n+target\n\\ No newline at end of file\n";
    let hunks = extract_patch_hunks(patch);
    assert_eq!(hunks.len(), 2);
    assert_eq!((hunks[0].added, hunks[0].deleted), (0, 2));
    assert_eq!(hunks[0].patch, "@@ -1,2 +0,0 @@\n-a\n-b");
    assert_eq!((hunks[1].added, hunks[1].deleted), (1, 0));
}

#[test]
fn counts_blank_context_lines_without_a_leading_space() {
    // `diff.suppressBlankEmpty` drops the space before an empty context line.
    let hunk = &extract_patch_hunks("@@ -1,3 +1,3 @@\n a\n\n-b\n+B\n")[0];
    let numbers: Vec<_> = hunk
        .lines()
        .iter()
        .map(|line| (line.kind, line.old, line.new))
        .collect();
    assert_eq!(
        numbers,
        [
            (LineKind::Context, Some(1), Some(1)),
            (LineKind::Context, Some(2), Some(2)),
            (LineKind::Deleted, Some(3), None),
            (LineKind::Added, None, Some(3)),
        ]
    );
}
