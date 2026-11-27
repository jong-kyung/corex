use super::*;

#[test]
fn reads_new_paths_with_spaces_quotes_and_renames() {
    let path = |patch: &str| new_path_from_patch(patch);
    assert_eq!(
        path("diff --git a/src/a.rs b/src/a.rs\n").as_deref(),
        Some("src/a.rs")
    );
    assert_eq!(
        path("diff --git a/x b b/x b\n--- a/x b\t\n").as_deref(),
        Some("x b")
    );
    assert_eq!(
        path("diff --git a/a b b/c d\nsimilarity index 90%\nrename from a b\nrename to c d\n@@ -1 +1 @@\n")
            .as_deref(),
        Some("c d")
    );
    assert_eq!(
        path(r#"diff --git "a/caf\303\251.txt" "b/caf\303\251.txt""#).as_deref(),
        Some("café.txt")
    );
    assert_eq!(
        path(r#"diff --git a/x "b/tab\there""#).as_deref(),
        Some("tab\there")
    );
}

#[test]
fn detects_only_git_binary_diagnostics() {
    assert!(is_binary_patch(
        "diff --git a/x b/x\nBinary files a/x and b/x differ\n"
    ));
    assert!(!is_binary_patch(
        "@@ -1 +1 @@\n+Binary files a/foo and b/foo differ\n"
    ));
}

#[test]
fn sorts_directories_before_files() {
    let mut paths = vec!["b.txt", "a/z.txt", "A.txt", "a/b/c.txt"];
    paths.sort_by(|left, right| file_sort(left, right));
    assert_eq!(paths, ["a/b/c.txt", "a/z.txt", "A.txt", "b.txt"]);

    // A file replaced by a directory puts `a` and `a/x` in one review.
    let mut replaced = vec!["a", "b/y", "a/x", "b"];
    replaced.sort_by(|left, right| file_sort(left, right));
    assert_eq!(replaced, ["a/x", "b/y", "a", "b"]);
}

#[test]
fn file_sort_is_a_total_order() {
    let paths = ["a", "a/x", "a/x/y", "b", "b/y", "A", "a.txt", "a/b.txt"];
    for left in paths {
        for middle in paths {
            for right in paths {
                if file_sort(left, middle).is_le() && file_sort(middle, right).is_le() {
                    assert!(file_sort(left, right).is_le(), "{left} {middle} {right}");
                }
            }
        }
    }
}

#[test]
fn formats_sizes_like_codiff() {
    assert_eq!(format_bytes(512), "512 B");
    assert_eq!(format_bytes(1536), "1.5 KiB");
    assert_eq!(format_bytes(3 * 1024 * 1024), "3.0 MiB");
    assert_eq!(format_bytes(20 * 1024 * 1024), "20 MiB");
}
