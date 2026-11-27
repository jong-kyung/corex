#[path = "../../corex-core/tests/support/mod.rs"]
mod support;

use std::process::Command;

use serde_json::json;
use support::{Repo, lines, replace_line};

/// `a.txt` has two hunks, and `b.txt`, `c.txt`, and the generated `Cargo.lock` have one each.
fn review() -> Repo {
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
    repo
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
    let repo = review();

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
