//! `corex install` and `corex uninstall` against a Rex configuration in a temporary
//! directory, with a stand-in for `rex` that logs how it was called.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Output};

use tempfile::TempDir;

fn corex(config: &Path, rex: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_corex"))
        .args(args)
        .env("REX_CONFIG", config.join("init.lua"))
        .env("COREX_REX_PATH", rex)
        .output()
        .unwrap()
}

fn fake_rex(dir: &Path) -> std::path::PathBuf {
    let path = dir.join("rex");
    let log = dir.join("calls");
    std::fs::write(
        &path,
        format!("#!/bin/sh\necho \"$*\" >> '{}'\n", log.display()),
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

#[test]
fn install_keeps_the_settings_and_uninstall_removes_everything() {
    let config = TempDir::new().unwrap();
    let bin = TempDir::new().unwrap();
    let rex = fake_rex(bin.path());
    let init = config.path().join("init.lua");
    std::fs::write(&init, "rex.bind(\"cmd+d\", \"pane.split\")").unwrap();

    let output = corex(config.path(), &rex, &["install"]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        read(&init),
        "rex.bind(\"cmd+d\", \"pane.split\")\nrequire(\"corex\")\n"
    );
    let action = read(&config.path().join("corex_open.lua"));
    let line = format!("local BIN = \"{}\"\n", env!("CARGO_BIN_EXE_corex"));
    assert!(action.contains(&line), "{action}");
    assert!(read(&bin.path().join("calls")).contains("config reload"));

    // A second install writes the action anew but keeps the settings and the one line.
    let settings = config.path().join("corex.lua");
    let edited = read(&settings).replace("-- placement = \"overlay\"", "placement = \"tab\"");
    std::fs::write(&settings, &edited).unwrap();
    std::fs::write(config.path().join("corex_open.lua"), "old").unwrap();
    let output = corex(config.path(), &rex, &["install"]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(read(&settings), edited);
    assert!(read(&config.path().join("corex_open.lua")).contains(&line));
    assert_eq!(read(&init).matches("require(\"corex\")").count(), 1);

    let output = corex(config.path(), &rex, &["uninstall"]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(read(&init), "rex.bind(\"cmd+d\", \"pane.split\")\n");
    assert!(!settings.exists());
    assert!(!config.path().join("corex_open.lua").exists());
}

#[test]
fn install_says_how_to_reload_when_rex_cannot() {
    let config = TempDir::new().unwrap();
    let output = corex(config.path(), Path::new("/nonexistent/rex"), &["install"]);
    assert!(output.status.success(), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("rex config reload"), "{stderr}");
    assert_eq!(
        read(&config.path().join("init.lua")),
        "require(\"corex\")\n"
    );
}
