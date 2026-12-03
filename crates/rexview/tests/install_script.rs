//! `install.sh` against a release in a temporary directory, which it reads through a
//! `file://` URL.

use std::path::Path;
use std::process::{Command, Output};

use tempfile::TempDir;

/// A release with an archive for every platform, each holding this build of rexview.
fn release() -> TempDir {
    release_of(&std::fs::read(env!("CARGO_BIN_EXE_rexview")).unwrap())
}

/// A release whose archives hold `program` as rexview.
fn release_of(program: &[u8]) -> TempDir {
    let dir = TempDir::new().unwrap();
    std::fs::write(dir.path().join("rexview"), program).unwrap();
    std::fs::set_permissions(
        dir.path().join("rexview"),
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .unwrap();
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
    }
    let sums = Command::new("sh")
        .arg("-c")
        .arg("(sha256sum rexview-*.tar.gz 2>/dev/null || shasum -a 256 rexview-*.tar.gz) > rexview-checksum.txt")
        .current_dir(dir.path())
        .status()
        .unwrap();
    assert!(sums.success());
    dir
}

/// Puts `text` in place of the release's checksum file.
fn write_checksums(release: &Path, text: &str) {
    std::fs::write(release.join("rexview-checksum.txt"), text).unwrap();
}

/// Runs install.sh against `release`, with `env` besides.
fn install(release: &Path, home: &Path, env: &[(&str, &str)]) -> Output {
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
        .envs(env.iter().copied())
        .output()
        .unwrap()
}

#[test]
fn installs_the_release_for_this_machine_in_local_bin() {
    let release = release();
    let home = TempDir::new().unwrap();
    let output = install(release.path(), home.path(), &[]);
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
    let sums = std::fs::read_to_string(release.path().join("rexview-checksum.txt")).unwrap();
    let wrong: String = sums
        .lines()
        .map(|line| {
            format!(
                "{}  {}\n",
                "0".repeat(64),
                line.split_whitespace().nth(1).unwrap()
            )
        })
        .collect();
    write_checksums(release.path(), &wrong);
    let home = TempDir::new().unwrap();
    let output = install(release.path(), home.path(), &[]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("doesn't match its checksum"));
    assert!(!home.path().join(".local/bin").exists());
}

#[test]
fn keeps_the_installed_rexview_when_the_new_one_doesnt_run() {
    let release = release_of(b"#!/bin/sh\nexit 3\n");
    let home = TempDir::new().unwrap();
    let bin = home.path().join(".local/bin");
    std::fs::create_dir_all(&bin).unwrap();
    let installed = bin.join("rexview");
    std::fs::write(&installed, "#!/bin/sh\necho rexview 0.0.1\n").unwrap();
    let output = install(release.path(), home.path(), &[]);
    assert!(!output.status.success(), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("doesn't run"),
        "{output:?}"
    );
    assert_eq!(
        std::fs::read_to_string(&installed).unwrap(),
        "#!/bin/sh\necho rexview 0.0.1\n"
    );
    let left: Vec<_> = std::fs::read_dir(&bin)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(left, ["rexview"], "nothing staged is left");
}

#[test]
fn installs_no_rexview_of_another_version_than_asked_for() {
    let home = TempDir::new().unwrap();
    let installed = home.path().join(".local/bin/rexview");
    let release = release_of(b"#!/bin/sh\necho rexview 0.0.9\n");
    let output = install(
        release.path(),
        home.path(),
        &[("REXVIEW_VERSION", "v1.2.3")],
    );
    assert!(!output.status.success(), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("1.2.3"),
        "{output:?}"
    );
    assert!(!installed.exists());

    // Without a version asked for, it must still be rexview.
    let release = release_of(b"#!/bin/sh\necho other 1.0\n");
    let output = install(release.path(), home.path(), &[]);
    assert!(!output.status.success(), "{output:?}");
    assert!(!installed.exists());
}

#[test]
fn installs_nothing_when_the_checksum_cant_be_worked_out() {
    let release = release();
    // An empty checksum file, and a sha256sum that fails without a word.
    write_checksums(release.path(), "");
    let tools = TempDir::new().unwrap();
    let failing = tools.path().join("sha256sum");
    std::fs::write(&failing, "#!/bin/sh\nexit 1\n").unwrap();
    std::fs::set_permissions(
        &failing,
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .unwrap();
    let path = format!(
        "{}:{}",
        tools.path().display(),
        std::env::var("PATH").unwrap()
    );
    let home = TempDir::new().unwrap();
    let output = install(release.path(), home.path(), &[("PATH", &path)]);
    assert!(!output.status.success(), "{output:?}");
    assert!(!home.path().join(".local/bin/rexview").exists());
}

#[test]
fn installs_nothing_the_checksum_file_has_no_line_for() {
    let release = release();
    let sums = std::fs::read_to_string(release.path().join("rexview-checksum.txt")).unwrap();
    // Every line but this machine's, whose archive name each other one ends like.
    let others: String = sums
        .lines()
        .map(|line| line.replace(".tar.gz", ".zip") + "\n")
        .collect();
    write_checksums(release.path(), &others);
    let home = TempDir::new().unwrap();
    let output = install(release.path(), home.path(), &[]);
    assert!(!output.status.success(), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("no checksum"),
        "{output:?}"
    );
    assert!(!home.path().join(".local/bin").exists());
}

/// Whether the script's `in_rex` takes `rex` as Rex's, with `REX_BIN_DIR` set to
/// `bin_dir` and `PATH` holding only `path` and the system's programs.
fn takes_as_rex(bin_dir: Option<&Path>, path: &Path) -> bool {
    let script =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../install.sh")).unwrap();
    let start = script.find("in_rex() {").unwrap();
    let function = &script[start..start + script[start..].find("\n}\n").unwrap() + 3];
    let mut command = Command::new("sh");
    command
        .arg("-c")
        .arg(format!("{function}in_rex"))
        .env("PATH", format!("{}:/usr/bin:/bin", path.display()))
        .env_remove("REX_BIN_DIR");
    if let Some(bin_dir) = bin_dir {
        command.env("REX_BIN_DIR", bin_dir);
    }
    command.status().unwrap().success()
}

#[test]
fn only_rexs_own_rex_sets_rexview_up_in_rex() {
    let program = |body: &str| {
        let dir = TempDir::new().unwrap();
        let rex = dir.path().join("rex");
        std::fs::write(&rex, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&rex, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        dir
    };
    let rex = program(r#"[ "$1" = version ] && printf 'rex 0.1.0\ncommit: x\n'"#);
    // A deployment tool also named rex, which takes `version` for a task.
    let other = program("echo 'No Rexfile found' >&2; exit 1");
    let none = TempDir::new().unwrap();
    assert!(takes_as_rex(None, rex.path()));
    assert!(!takes_as_rex(None, other.path()));
    assert!(!takes_as_rex(None, none.path()));
    assert!(
        takes_as_rex(Some(rex.path()), none.path()),
        "in a Rex terminal"
    );
}
