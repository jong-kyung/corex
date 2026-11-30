//! `install.sh` against a release in a temporary directory, which it reads through a
//! `file://` URL.

use std::path::Path;
use std::process::{Command, Output};

use tempfile::TempDir;

/// A release with an archive for every platform, each holding this build of rexview.
fn release() -> TempDir {
    let dir = TempDir::new().unwrap();
    std::fs::copy(env!("CARGO_BIN_EXE_rexview"), dir.path().join("rexview")).unwrap();
    for target in [
        "aarch64-apple-darwin",
        "x86_64-apple-darwin",
        "aarch64-unknown-linux-musl",
        "x86_64-unknown-linux-musl",
    ] {
        let asset = format!("rexview-{target}.tar.gz");
        let packed = Command::new("tar")
            .args(["-czf", &asset, "rexview"])
            .current_dir(dir.path())
            .status()
            .unwrap();
        assert!(packed.success());
        let sum = Command::new("sh")
            .arg("-c")
            .arg(r#"(sha256sum "$1" 2>/dev/null || shasum -a 256 "$1") > "$1.sha256""#)
            .arg("sh")
            .arg(&asset)
            .current_dir(dir.path())
            .status()
            .unwrap();
        assert!(sum.success());
    }
    dir
}

fn install(release: &Path, home: &Path) -> Output {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../install.sh");
    Command::new("sh")
        .arg(script)
        // The script takes these over HOME, so a developer's own would reach outside.
        .env_remove("REXVIEW_INSTALL_DIR")
        .env_remove("REXVIEW_VERSION")
        .env("HOME", home)
        .env(
            "REXVIEW_DOWNLOAD_URL",
            format!("file://{}", release.display()),
        )
        .output()
        .unwrap()
}

#[test]
fn installs_the_release_for_this_machine_in_local_bin() {
    let release = release();
    let home = TempDir::new().unwrap();
    let output = install(release.path(), home.path());
    assert!(output.status.success(), "{output:?}");
    let installed = home.path().join(".local/bin/rexview");
    let version = Command::new(&installed).arg("--version").output().unwrap();
    assert!(String::from_utf8_lossy(&version.stdout).starts_with("rexview "));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("isn't on PATH"), "{stdout}");
}

#[test]
fn installs_nothing_that_fails_its_checksum() {
    let release = release();
    for entry in std::fs::read_dir(release.path()).unwrap() {
        let path = entry.unwrap().path();
        if path
            .extension()
            .is_some_and(|extension| extension == "sha256")
        {
            std::fs::write(&path, format!("{} -\n", "0".repeat(64))).unwrap();
        }
    }
    let home = TempDir::new().unwrap();
    let output = install(release.path(), home.path());
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("doesn't match its checksum"));
    assert!(!home.path().join(".local/bin").exists());
}
