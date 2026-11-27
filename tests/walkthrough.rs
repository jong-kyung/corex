mod support;

use std::process::Command;

use corex::repo::{ChangedFile, Options, read_state};
use corex::walkthrough::{check_hunk_ids, normalize};
use serde_json::json;
use support::{Repo, lines, replace_line};

/// `a.txt` has two hunks, and `b.txt`, `c.txt`, and the generated `Cargo.lock` have one each.
fn review() -> (Repo, Vec<ChangedFile>) {
    let repo = Repo::new();
    repo.write("a.txt", lines(40));
    repo.write("b.txt", "b\n");
    repo.write("c.txt", "c\n");
    repo.write("Cargo.lock", "version = 1\n");
    repo.commit_all("base");
    repo.write(
        "a.txt",
        replace_line(&replace_line(&lines(40), 2, "top"), 38, "bottom"),
    );
    repo.write("b.txt", "b2\n");
    repo.write("c.txt", "c2\n");
    repo.write("Cargo.lock", "version = 2\n");
    let files = read_state(repo.path(), None, Options::default())
        .unwrap()
        .files;
    (repo, files)
}

#[test]
fn normalizes_like_codiff() {
    let (_repo, files) = review();
    let input = json!({
        "version": 4,
        "kind": "narrative",
        "title": "  Tidy   things ",
        "focus": "Check the edits.",
        "chapters": [
            {
                "id": "core", "title": "Core", "icon": "bug", "blurb": "Main change.",
                "stops": [
                    {
                        "id": "s1", "title": "Both ends", "importance": "critical", "prose": "Edits both ends.",
                        "hunkIds": ["a.txt:unstaged:h2", "a.txt:unstaged:h1", " a.txt:unstaged:h1 "],
                        "notes": [
                            { "hunkId": "a.txt:unstaged:h1", "body": "Top edit." },
                            { "hunkId": "a.txt:unstaged:h1", "body": "Duplicate note." },
                            { "hunkId": "b.txt:unstaged:h1", "body": "Not in this stop." }
                        ]
                    },
                    { "id": "no-prose", "hunkIds": ["b.txt:unstaged:h1"], "prose": "  " },
                    { "id": "overlap", "hunkIds": ["a.txt:unstaged:h1"], "prose": "Already covered." },
                    { "id": "unknown", "hunkIds": ["nope:unstaged:h1"], "prose": "Does not resolve." }
                ]
            },
            { "id": "core", "title": "Duplicate", "stops": [{ "hunkIds": ["b.txt:unstaged:h1"], "prose": "Dropped." }] },
            { "icon": "sparkles", "stops": [{ "hunkIds": ["b.txt:unstaged:h1"], "importance": "huge", "prose": "B." }] }
        ],
        "support": [{ "id": "lock", "hunkIds": ["Cargo.lock:unstaged:h1"], "reason": "Lockfile" }]
    });

    insta::assert_debug_snapshot!(normalize(&input, &files).unwrap());
}

#[test]
fn reports_unresolved_hunk_ids_with_the_real_ones() {
    let (_repo, files) = review();
    let input = json!({ "chapters": [{ "stops": [{ "hunkIds": ["x:staged:h9", "a.txt:unstaged:h1", "x:staged:h9"] }] }] });
    assert_eq!(
        check_hunk_ids(&input, &files).unwrap_err().to_string(),
        "Unresolved hunk ids: x:staged:h9. This diff's hunk ids: a.txt:unstaged:h1, a.txt:unstaged:h2, b.txt:unstaged:h1, c.txt:unstaged:h1, Cargo.lock:unstaged:h1."
    );
    assert!(
        check_hunk_ids(
            &json!({ "support": [{ "hunkIds": ["c.txt:unstaged:h1"] }] }),
            &files
        )
        .is_ok()
    );
}

#[test]
fn rejects_documents_without_usable_stops() {
    let (_repo, files) = review();
    let error = |input: serde_json::Value| normalize(&input, &files).unwrap_err().to_string();
    assert_eq!(error(json!([])), "Narrative walkthrough is not an object.");
    assert!(error(json!({ "version": 3 })).contains("legacy v3"));
    assert_eq!(
        error(json!({ "chapters": [{ "stops": [{ "hunkIds": ["a.txt:unstaged:h1"] }] }] })),
        "Narrative walkthrough has no chapters with resolvable stops."
    );
}

fn corex(repo: &Repo, args: &[&str]) -> (bool, String, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_corex"))
        .args(args)
        .current_dir(repo.path())
        .output()
        .unwrap();
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).unwrap();
    (
        output.status.success(),
        text(output.stdout),
        text(output.stderr),
    )
}

#[test]
fn cli_checks_walkthrough_files() {
    let (repo, _files) = review();

    // Outside the repository so the file isn't itself a change.
    let outside = tempfile::TempDir::new().unwrap();
    let file = outside.path().join("walkthrough.json");
    let path = file.to_str().unwrap();
    let document = |hunk_id: &str| {
        json!({ "title": "T", "chapters": [{ "id": "c", "stops": [{ "hunkIds": [hunk_id], "prose": "p" }] }] }).to_string()
    };
    std::fs::write(&file, document("b.txt:unstaged:h1")).unwrap();
    let (ok, stdout, _) = corex(&repo, &["--walkthrough-file", path]);
    assert!(ok);
    assert_eq!(
        stdout,
        "Walkthrough \"T\" applies to this diff: 1 chapters, 1 stops, 3 support items.\n"
    );

    std::fs::write(&file, document("bogus:staged:h9")).unwrap();
    let (ok, _, stderr) = corex(&repo, &["--walkthrough-file", path]);
    assert!(!ok);
    assert!(stderr.starts_with(
        "corex: Walkthrough file could not be applied to this diff: Unresolved hunk ids: bogus:staged:h9. This diff's hunk ids: a.txt:unstaged:h1,"
    ));

    let (ok, _, stderr) = corex(&repo, &["--walkthrough-file", "missing.json"]);
    assert!(!ok && stderr.starts_with("corex: Could not read walkthrough file: "));
}

#[test]
fn hunk_ids_keep_whitespace_inside_file_paths() {
    let repo = Repo::new();
    repo.write("a  b.txt", "one\n");
    repo.commit_all("base");
    repo.write("a  b.txt", "two\n");
    let files = read_state(repo.path(), None, Options::default())
        .unwrap()
        .files;
    let input = json!({ "chapters": [{ "id": "c", "stops": [{
        "hunkIds": [" a  b.txt:unstaged:h1 "], "prose": "p",
        "notes": [{ "hunkId": "a  b.txt:unstaged:h1", "body": "Spaced path." }]
    }] }] });

    check_hunk_ids(&input, &files).unwrap();
    let stop = &normalize(&input, &files).unwrap().chapters[0].stops[0];
    assert_eq!(stop.group.hunk_ids, ["a  b.txt:unstaged:h1"]);
    assert_eq!(stop.group.notes[0].body, "Spaced path.");
}
