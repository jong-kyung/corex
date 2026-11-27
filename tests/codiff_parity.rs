//! Compares corex hunk ids with the installed Codiff app. Codiff prints a diff's real
//! hunk ids when a walkthrough file names an unknown one, which makes it an oracle.
//! Run with `cargo test --test codiff_parity -- --ignored` on a machine with `codiff`.

mod support;

use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use corex::hunks::walkthrough_hunks;
use corex::repo::{Options, read_state};
use corex::source::parse_target;
use support::{Repo, lines, replace_line};

/// Asks Codiff for the hunk ids of `args` in `repo`.
fn codiff_hunk_ids(repo: &Repo, args: &[&str]) -> Vec<String> {
    let outside = tempfile::TempDir::new().unwrap();
    let file = outside.path().join("probe.json");
    let probe = r#"{"version":4,"kind":"narrative","title":"t","focus":"t","chapters":[{"id":"c","title":"C","icon":"path","blurb":"b","stops":[{"id":"s","hunkIds":["corex-probe:none:h1"],"importance":"normal","prose":"p"}]}]}"#;
    std::fs::write(&file, probe).unwrap();
    let output = outside.path().join("output.txt");
    let log = std::fs::File::create(&output).unwrap();

    // One Codiff app at a time; parallel launches can hang.
    static CODIFF: Mutex<()> = Mutex::new(());
    let _guard = CODIFF
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut child = Command::new("codiff")
        .arg("--walkthrough-file")
        .arg(&file)
        .args(args)
        .current_dir(repo.path())
        .stdout(Stdio::from(log.try_clone().unwrap()))
        .stderr(Stdio::from(log))
        .spawn()
        .expect("the codiff command is not installed");
    let started = Instant::now();
    while child.try_wait().unwrap().is_none() {
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "codiff did not exit"
        );
        std::thread::sleep(Duration::from_millis(200));
    }

    let text = std::fs::read_to_string(output).unwrap();
    let ids = text
        .split("This diff's hunk ids: ")
        .nth(1)
        .unwrap_or_else(|| panic!("unexpected output: {text}"));
    let ids = ids.trim().trim_end_matches('.');
    assert!(
        !ids.contains(" more"),
        "keep scenarios under 20 hunks so Codiff lists them all"
    );
    ids.split(", ").map(str::to_owned).collect()
}

fn corex_hunk_ids(repo: &Repo, args: &[&str]) -> Vec<String> {
    let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
    let target = parse_target(&args, repo.path()).unwrap();
    let state = read_state(&target.repo, target.source.as_ref(), Options::default()).unwrap();
    walkthrough_hunks(&state.files)
        .into_iter()
        .map(|hunk| hunk.id)
        .collect()
}

fn assert_parity(repo: &Repo, args: &[&str]) {
    assert_eq!(
        corex_hunk_ids(repo, args),
        codiff_hunk_ids(repo, args),
        "args {args:?}"
    );
}

#[test]
#[ignore = "needs the Codiff app"]
fn working_tree_matches_codiff() {
    let repo = Repo::new();
    repo.write("a.txt", lines(40));
    repo.write("gone.txt", "bye\n");
    repo.write("old.txt", lines(5));
    repo.write("Cargo.lock", "version = 1\n");
    repo.write("spaces.txt", "a b\n");
    repo.commit_all("base");
    let staged = replace_line(&lines(40), 2, "staged");
    repo.write("a.txt", &staged);
    repo.git(&["add", "a.txt"]);
    repo.write("a.txt", replace_line(&staged, 38, "unstaged"));
    repo.git(&["mv", "old.txt", "new.txt"]);
    std::fs::remove_file(repo.path().join("gone.txt")).unwrap();
    repo.write("Cargo.lock", "version = 2\n");
    repo.write("spaces.txt", "a   b\n");
    repo.write("notes.md", "one\ntwo\n");
    repo.write("blob.bin", [0u8, 1, 2]);
    repo.write("node_modules/pkg/index.js", "x\n");

    assert_parity(&repo, &[]);
}

#[test]
#[ignore = "needs the Codiff app"]
fn commits_ranges_and_branches_match_codiff() {
    let repo = Repo::new();
    repo.write("a.txt", lines(40));
    repo.write("move-me.txt", lines(3));
    repo.commit_all("root");
    repo.git(&["switch", "-q", "-c", "feature"]);
    repo.write(
        "a.txt",
        replace_line(&replace_line(&lines(40), 3, "top"), 37, "bottom"),
    );
    repo.git(&["mv", "move-me.txt", "moved.txt"]);
    repo.write("image.png", [0u8, 159, 146, 150]);
    repo.write("dist/app.min.js", "a();\n");
    repo.commit_all("change");
    repo.write("a.txt", replace_line(&lines(40), 20, "local"));

    for args in [
        &["HEAD"][..],
        &["HEAD~1"],
        &["main..feature"],
        &["main...feature"],
        &["main"],
    ] {
        assert_parity(&repo, args);
    }
}
