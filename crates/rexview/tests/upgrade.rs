//! `rexview upgrade` against releases a local web server stands in for.

mod http;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use http::{Server, serve_release, serve_release_reporting};
use tempfile::TempDir;

/// A copy of rexview at `path` under `dir`, as an install that the upgrade may replace.
fn copy_rexview(dir: &Path, path: &str) -> PathBuf {
    let copy = dir.join(path);
    std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
    std::fs::copy(env!("CARGO_BIN_EXE_rexview"), &copy).unwrap();
    copy
}

fn upgrade(rexview: &Path, server: &Server, args: &[&str]) -> Output {
    let mut command = Command::new(rexview);
    command
        .arg("upgrade")
        .args(args)
        .env("REXVIEW_RELEASES_URL", format!("{}/releases", server.url));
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
    panic!("{} stayed busy", rexview.display());
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn upgrade_replaces_rexview_with_the_latest_release() {
    let server = Server::start();
    serve_release(&server, "9.9.9", true, None);
    let dir = TempDir::new().unwrap();
    let rexview = copy_rexview(dir.path(), "bin/rexview");

    let output = upgrade(&rexview, &server, &["--check"]);
    assert!(output.status.success(), "{output:?}");
    assert!(
        stdout(&output).contains("rexview 9.9.9 is out"),
        "{output:?}"
    );
    assert_eq!(
        *server.asked.lock().unwrap(),
        ["/releases/latest"],
        "a check downloads nothing"
    );

    let output = upgrade(&rexview, &server, &[]);
    assert!(output.status.success(), "{output:?}");
    assert!(stdout(&output).contains("with 9.9.9"), "{output:?}");
    let version = Command::new(&rexview).arg("--version").output().unwrap();
    assert_eq!(stdout(&version), "rexview 9.9.9\n");
    // Only rexview is left in the directory, with no staged file beside it.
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
    let rexview = copy_rexview(dir.path(), "bin/rexview");
    let output = upgrade(&rexview, &server, &["v0.0.1"]);
    assert!(output.status.success(), "{output:?}");
    let version = Command::new(&rexview).arg("--version").output().unwrap();
    assert_eq!(stdout(&version), "rexview 0.0.1\n");
}

#[test]
fn upgrade_leaves_rexview_when_the_archive_fails_its_checksum() {
    let server = Server::start();
    serve_release(&server, "9.9.9", true, Some(&"0".repeat(64)));
    let dir = TempDir::new().unwrap();
    let rexview = copy_rexview(dir.path(), "bin/rexview");
    let output = upgrade(&rexview, &server, &[]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("doesn't match its checksum"));
    let same =
        std::fs::read(&rexview).unwrap() == std::fs::read(env!("CARGO_BIN_EXE_rexview")).unwrap();
    assert!(same, "rexview stays as it is");
}

#[test]
fn upgrade_leaves_homebrews_rexview_and_builds_alone() {
    let server = Server::start();
    serve_release(&server, "9.9.9", true, None);
    let dir = TempDir::new().unwrap();
    let rexview = copy_rexview(dir.path(), "Cellar/rexview/0.1.0/bin/rexview");
    let output = upgrade(&rexview, &server, &[]);
    assert!(output.status.success(), "{output:?}");
    assert!(
        stdout(&output).contains("brew upgrade jong-kyung/tap/rexview"),
        "{output:?}"
    );
    let same =
        std::fs::read(&rexview).unwrap() == std::fs::read(env!("CARGO_BIN_EXE_rexview")).unwrap();
    assert!(same, "Homebrew's rexview stays");

    let output = upgrade(Path::new(env!("CARGO_BIN_EXE_rexview")), &server, &[]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("is a build"));
}

#[test]
fn upgrade_says_when_there_is_no_such_release() {
    let server = Server::start();
    let dir = TempDir::new().unwrap();
    let rexview = copy_rexview(dir.path(), "bin/rexview");
    let output = upgrade(&rexview, &server, &["--check"]);
    assert!(String::from_utf8_lossy(&output.stderr).contains("rexview has no release yet."));
    let output = upgrade(&rexview, &server, &["0.0.2"]);
    assert!(String::from_utf8_lossy(&output.stderr).contains("rexview has no release 0.0.2."));
}

#[test]
fn upgrade_without_a_version_never_goes_back() {
    let server = Server::start();
    // Older than this rexview, as the latest release is next to a prerelease installed.
    serve_release(&server, "0.0.1", true, None);
    let dir = TempDir::new().unwrap();
    let rexview = copy_rexview(dir.path(), "bin/rexview");
    for args in [&[][..], &["--check"]] {
        let output = upgrade(&rexview, &server, args);
        assert!(output.status.success(), "{output:?}");
        assert!(
            stdout(&output).contains("No release is newer than rexview"),
            "{output:?}"
        );
    }
    let same =
        std::fs::read(&rexview).unwrap() == std::fs::read(env!("CARGO_BIN_EXE_rexview")).unwrap();
    assert!(same, "rexview stays as it is");
}

#[test]
fn upgrade_points_homebrew_and_builds_elsewhere_without_asking_github() {
    // A server with no release, as when GitHub can't answer.
    let server = Server::start();
    let dir = TempDir::new().unwrap();
    let rexview = copy_rexview(dir.path(), "Cellar/rexview/0.1.0/bin/rexview");
    let output = upgrade(&rexview, &server, &[]);
    assert!(output.status.success(), "{output:?}");
    assert!(
        stdout(&output).contains("brew upgrade jong-kyung/tap/rexview"),
        "{output:?}"
    );
    let output = upgrade(Path::new(env!("CARGO_BIN_EXE_rexview")), &server, &[]);
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("is a build"),
        "{output:?}"
    );
    assert!(server.asked.lock().unwrap().is_empty());
}

#[test]
fn upgrade_leaves_rexview_when_the_release_holds_another_version() {
    let server = Server::start();
    serve_release_reporting(&server, "9.9.9", "9.9.8", true, None);
    let dir = TempDir::new().unwrap();
    let rexview = copy_rexview(dir.path(), "bin/rexview");
    let output = upgrade(&rexview, &server, &[]);
    assert!(!output.status.success(), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("9.9.8"),
        "{output:?}"
    );
    let version = Command::new(&rexview).arg("--version").output().unwrap();
    assert_eq!(
        stdout(&version),
        format!("rexview {}\n", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn upgrade_help_says_how_to_use_it() {
    let server = Server::start();
    let dir = TempDir::new().unwrap();
    let rexview = copy_rexview(dir.path(), "bin/rexview");
    for flag in ["--help", "-h"] {
        let output = upgrade(&rexview, &server, &[flag]);
        assert!(output.status.success(), "{output:?}");
        assert!(
            stdout(&output).starts_with("Usage: rexview upgrade [VERSION] [--check]"),
            "{output:?}"
        );
    }
    assert!(
        server.asked.lock().unwrap().is_empty(),
        "help asks GitHub nothing"
    );
}

#[test]
fn upgrade_leaves_rexview_when_the_checksums_name_no_archive_for_it() {
    let server = Server::start();
    serve_release(&server, "9.9.9", true, None);
    server.serve(
        "/downloads/9.9.9/rexview-checksum.txt",
        format!("{}  rexview-other.tar.gz\n", "0".repeat(64)),
    );
    let dir = TempDir::new().unwrap();
    let rexview = copy_rexview(dir.path(), "bin/rexview");
    let output = upgrade(&rexview, &server, &[]);
    assert!(!output.status.success(), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("have none of"),
        "{output:?}"
    );
    let version = Command::new(&rexview).arg("--version").output().unwrap();
    assert_eq!(
        stdout(&version),
        format!("rexview {}\n", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn upgrade_takes_only_the_version_asked_for() {
    let server = Server::start();
    serve_release(&server, "8.0.0", false, None);
    let at = |file: &str| format!("{}/downloads/8.0.0/{file}", server.url);
    let release = serde_json::json!({
        "tag_name": "v8.0.0",
        "assets": [
            { "name": http::archive_name(), "browser_download_url": at(&http::archive_name()) },
            { "name": "rexview-checksum.txt", "browser_download_url": at("rexview-checksum.txt") },
        ],
    });
    server.serve("/releases/tags/v7.0.0", release.to_string());
    let dir = TempDir::new().unwrap();
    let rexview = copy_rexview(dir.path(), "bin/rexview");
    for args in [&["7.0.0", "--check"][..], &["7.0.0"]] {
        let output = upgrade(&rexview, &server, args);
        assert!(!output.status.success(), "{args:?}: {output:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("Asked for rexview 7.0.0"),
            "{output:?}"
        );
    }
    let version = Command::new(&rexview).arg("--version").output().unwrap();
    assert_eq!(
        stdout(&version),
        format!("rexview {}\n", env!("CARGO_PKG_VERSION"))
    );
}
