//! `corex upgrade` against releases a local web server stands in for.

mod http;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use http::{Server, serve_release};
use tempfile::TempDir;

/// A copy of corex at `path` under `dir`, as an install that the upgrade may replace.
fn copy_corex(dir: &Path, path: &str) -> PathBuf {
    let copy = dir.join(path);
    std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
    std::fs::copy(env!("CARGO_BIN_EXE_corex"), &copy).unwrap();
    copy
}

fn upgrade(corex: &Path, server: &Server, args: &[&str]) -> Output {
    let mut command = Command::new(corex);
    command
        .arg("upgrade")
        .args(args)
        .env("COREX_RELEASES_URL", format!("{}/releases", server.url));
    // On Linux a copy just written can't run while another test's fork still holds it
    // open for writing, so it is tried again for a moment.
    for _ in 0..100 {
        match command.output() {
            Err(error) if error.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            output => return output.unwrap(),
        }
    }
    panic!("{} stayed busy", corex.display());
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn upgrade_replaces_corex_with_the_latest_release() {
    let server = Server::start();
    serve_release(&server, "9.9.9", true, None);
    let dir = TempDir::new().unwrap();
    let corex = copy_corex(dir.path(), "bin/corex");

    let output = upgrade(&corex, &server, &["--check"]);
    assert!(output.status.success(), "{output:?}");
    assert!(stdout(&output).contains("corex 9.9.9 is out"), "{output:?}");
    assert_eq!(
        *server.asked.lock().unwrap(),
        ["/releases/latest"],
        "a check downloads nothing"
    );

    let output = upgrade(&corex, &server, &[]);
    assert!(output.status.success(), "{output:?}");
    assert!(stdout(&output).contains("with 9.9.9"), "{output:?}");
    let version = Command::new(&corex).arg("--version").output().unwrap();
    assert_eq!(stdout(&version), "corex 9.9.9\n");
    // Only corex is left in the directory, with no staged file beside it.
    assert_eq!(
        std::fs::read_dir(dir.path().join("bin")).unwrap().count(),
        1
    );
}

#[test]
fn upgrade_installs_the_version_asked_for() {
    let server = Server::start();
    serve_release(&server, "9.9.9", true, None);
    serve_release(&server, "0.0.1", false, None);
    let dir = TempDir::new().unwrap();
    let corex = copy_corex(dir.path(), "bin/corex");
    let output = upgrade(&corex, &server, &["v0.0.1"]);
    assert!(output.status.success(), "{output:?}");
    let version = Command::new(&corex).arg("--version").output().unwrap();
    assert_eq!(stdout(&version), "corex 0.0.1\n");
}

#[test]
fn upgrade_leaves_corex_when_the_archive_fails_its_checksum() {
    let server = Server::start();
    serve_release(&server, "9.9.9", true, Some(&"0".repeat(64)));
    let dir = TempDir::new().unwrap();
    let corex = copy_corex(dir.path(), "bin/corex");
    let output = upgrade(&corex, &server, &[]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("doesn't match its checksum"));
    let same =
        std::fs::read(&corex).unwrap() == std::fs::read(env!("CARGO_BIN_EXE_corex")).unwrap();
    assert!(same, "corex stays as it is");
}

#[test]
fn upgrade_leaves_homebrews_corex_and_builds_alone() {
    let server = Server::start();
    serve_release(&server, "9.9.9", true, None);
    let dir = TempDir::new().unwrap();
    let corex = copy_corex(dir.path(), "Cellar/corex/0.1.0/bin/corex");
    let output = upgrade(&corex, &server, &[]);
    assert!(output.status.success(), "{output:?}");
    assert!(
        stdout(&output).contains("brew upgrade jong-kyung/tap/corex"),
        "{output:?}"
    );
    let same =
        std::fs::read(&corex).unwrap() == std::fs::read(env!("CARGO_BIN_EXE_corex")).unwrap();
    assert!(same, "Homebrew's corex stays");

    let output = upgrade(Path::new(env!("CARGO_BIN_EXE_corex")), &server, &[]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("is a build"));
}

#[test]
fn upgrade_says_when_there_is_no_such_release() {
    let server = Server::start();
    let dir = TempDir::new().unwrap();
    let corex = copy_corex(dir.path(), "bin/corex");
    let output = upgrade(&corex, &server, &["--check"]);
    assert!(String::from_utf8_lossy(&output.stderr).contains("corex has no release yet."));
    let output = upgrade(&corex, &server, &["0.0.2"]);
    assert!(String::from_utf8_lossy(&output.stderr).contains("corex has no release 0.0.2."));
}

#[test]
fn upgrade_without_a_version_never_goes_back() {
    let server = Server::start();
    // Older than this corex, as the latest release is next to a prerelease installed.
    serve_release(&server, "0.0.1", true, None);
    let dir = TempDir::new().unwrap();
    let corex = copy_corex(dir.path(), "bin/corex");
    for args in [&[][..], &["--check"]] {
        let output = upgrade(&corex, &server, args);
        assert!(output.status.success(), "{output:?}");
        assert!(
            stdout(&output).contains("No release is newer than corex"),
            "{output:?}"
        );
    }
    let same =
        std::fs::read(&corex).unwrap() == std::fs::read(env!("CARGO_BIN_EXE_corex")).unwrap();
    assert!(same, "corex stays as it is");
}

#[test]
fn upgrade_points_homebrew_and_builds_elsewhere_without_asking_github() {
    // A server with no release, as when GitHub can't answer.
    let server = Server::start();
    let dir = TempDir::new().unwrap();
    let corex = copy_corex(dir.path(), "Cellar/corex/0.1.0/bin/corex");
    let output = upgrade(&corex, &server, &[]);
    assert!(output.status.success(), "{output:?}");
    assert!(
        stdout(&output).contains("brew upgrade jong-kyung/tap/corex"),
        "{output:?}"
    );
    let output = upgrade(Path::new(env!("CARGO_BIN_EXE_corex")), &server, &[]);
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("is a build"),
        "{output:?}"
    );
    assert!(server.asked.lock().unwrap().is_empty());
}
