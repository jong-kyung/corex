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
    // An older install's action, which corex wrote, so a new one replaces it.
    std::fs::write(
        config.path().join("corex_open.lua"),
        "-- corex writes this file. Do not edit it.\nlocal BIN = \"/old/corex\"\n",
    )
    .unwrap();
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

/// Runs corex with `REX_CONFIG` at `init` itself.
fn corex_with_init(init: &Path, rex: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_corex"))
        .args(args)
        .env("REX_CONFIG", init)
        .env("COREX_REX_PATH", rex)
        .output()
        .unwrap()
}

#[test]
fn install_refuses_a_rex_config_that_names_corexs_own_files() {
    let config = TempDir::new().unwrap();
    let bin = TempDir::new().unwrap();
    let rex = fake_rex(bin.path());
    for name in ["corex.lua", "corex_open.lua"] {
        let init = config.path().join(name);
        std::fs::write(&init, "rex.bind(\"cmd+d\", \"pane.split\")\n").unwrap();
        let output = corex_with_init(&init, &rex, &["install"]);
        assert!(!output.status.success(), "{output:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("REX_CONFIG"),
            "{output:?}"
        );
        assert_eq!(read(&init), "rex.bind(\"cmd+d\", \"pane.split\")\n");
        std::fs::remove_file(&init).unwrap();
    }
    assert_eq!(
        std::fs::read_dir(config.path()).unwrap().count(),
        0,
        "nothing written"
    );
}

#[test]
fn install_and_uninstall_leave_files_that_arent_corexs() {
    let config = TempDir::new().unwrap();
    let bin = TempDir::new().unwrap();
    let rex = fake_rex(bin.path());
    let mine = "-- my own action\n";
    std::fs::write(config.path().join("corex_open.lua"), mine).unwrap();
    std::fs::write(config.path().join("init.lua"), "keep()\n").unwrap();
    let output = corex(config.path(), &rex, &["install"]);
    assert!(!output.status.success(), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("isn't corex's"),
        "{output:?}"
    );
    assert_eq!(read(&config.path().join("corex_open.lua")), mine);
    assert_eq!(
        read(&config.path().join("init.lua")),
        "keep()\n",
        "nothing written"
    );
    assert!(!config.path().join("corex.lua").exists());

    // Settings someone else wrote stay on uninstall too.
    std::fs::write(config.path().join("corex.lua"), "-- my settings\n").unwrap();
    std::fs::write(
        config.path().join("init.lua"),
        "keep()\nrequire(\"corex\")\n",
    )
    .unwrap();
    let output = corex(config.path(), &rex, &["uninstall"]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(read(&config.path().join("init.lua")), "keep()\n");
    assert_eq!(read(&config.path().join("corex.lua")), "-- my settings\n");
    assert_eq!(read(&config.path().join("corex_open.lua")), mine);
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("isn't corex's"),
        "{output:?}"
    );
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

#[test]
fn install_keeps_the_link_corex_was_run_by() {
    let config = TempDir::new().unwrap();
    let bin = TempDir::new().unwrap();
    let rex = fake_rex(bin.path());
    let link = bin.path().join("corex");
    std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_corex"), &link).unwrap();
    let line = format!("local BIN = \"{}\"\n", link.display());

    // Run by its path, and found on PATH.
    let output = Command::new(&link)
        .arg("install")
        .env("REX_CONFIG", config.path().join("init.lua"))
        .env("COREX_REX_PATH", &rex)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(read(&config.path().join("corex_open.lua")).contains(&line));
    std::fs::remove_file(config.path().join("corex_open.lua")).unwrap();
    let path = format!(
        "{}:{}",
        bin.path().display(),
        std::env::var("PATH").unwrap()
    );
    let output = Command::new("corex")
        .arg("install")
        .env("PATH", path)
        .env("REX_CONFIG", config.path().join("init.lua"))
        .env("COREX_REX_PATH", &rex)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(read(&config.path().join("corex_open.lua")).contains(&line));
}

#[test]
fn arguments_needn_t_be_utf8() {
    use std::os::unix::ffi::OsStrExt;
    let name = std::ffi::OsStr::from_bytes(b"walk\xff.json");
    let output = Command::new(env!("CARGO_BIN_EXE_corex"))
        .arg("--walkthrough-file")
        .arg(name)
        .current_dir(std::env::temp_dir())
        .output()
        .unwrap();
    // corex fails on the missing file or repository, but doesn't panic.
    assert_eq!(output.status.code(), Some(1), "{output:?}");
}

/// A home for `corex implode` with corex's settings, state, and cache, an install in
/// Rex, and every variable that names them pointing inside it.
struct Home {
    dir: TempDir,
}

impl Home {
    fn new() -> Self {
        let dir = TempDir::new().unwrap();
        for file in [
            "config/corex/config.toml",
            "state/corex/drafts.json",
            "cache/corex/walkthroughs/w.json",
            "rex/corex.lua",
            "rex/corex_open.lua",
        ] {
            let path = dir.path().join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "").unwrap();
        }
        std::fs::write(
            dir.path().join("rex/init.lua"),
            "keep()\nrequire(\"corex\")\n",
        )
        .unwrap();
        std::fs::create_dir(dir.path().join("bin")).unwrap();
        Self { dir }
    }

    fn path(&self, path: &str) -> std::path::PathBuf {
        self.dir.path().join(path)
    }

    /// Runs `program` with `args`, and nothing on stdin.
    fn run(&self, program: &Path, args: &[&str]) -> Output {
        self.run_with(program, args, &[])
    }

    /// Runs `program` with `args` and the variables in `env` over the home's.
    fn run_with(&self, program: &Path, args: &[&str], env: &[(&str, &str)]) -> Output {
        let mut command = Command::new(program);
        command
            .args(args)
            .env("HOME", self.path("home"))
            .env("XDG_CONFIG_HOME", self.path("config"))
            .env("XDG_STATE_HOME", self.path("state"))
            .env("XDG_CACHE_HOME", self.path("cache"))
            .env("REX_CONFIG", self.path("rex/init.lua"))
            .env("COREX_REX_PATH", fake_rex(&self.path("bin")))
            .envs(env.iter().map(|(name, path)| (name, self.path(path))))
            .stdin(std::process::Stdio::null());
        // On Linux a copy just written can't run while another test's fork still holds
        // it open for writing, so it is tried again for a moment.
        for _ in 0..100 {
            match command.output() {
                Err(error) if error.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                output => return output.unwrap(),
            }
        }
        panic!("{} stayed busy", program.display());
    }

    /// A copy of corex at `path`, as an install put in place by hand.
    fn copy_corex(&self, path: &str) -> std::path::PathBuf {
        let copy = self.path(path);
        std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
        std::fs::copy(env!("CARGO_BIN_EXE_corex"), &copy).unwrap();
        copy
    }
}

#[test]
fn implode_removes_corex_and_everything_it_keeps() {
    let home = Home::new();
    let corex = home.copy_corex("local/corex");
    let link = home.path("bin/corex");
    std::os::unix::fs::symlink(&corex, &link).unwrap();

    let output = home.run(&link, &["implode", "--yes"]);
    assert!(output.status.success(), "{output:?}");
    for gone in [
        "config/corex",
        "state/corex",
        "cache/corex",
        "rex/corex.lua",
        "rex/corex_open.lua",
    ] {
        assert!(!home.path(gone).exists(), "{gone} is gone");
    }
    assert_eq!(read(&home.path("rex/init.lua")), "keep()\n");
    assert!(
        !corex.exists() && !link.is_symlink(),
        "corex and its link are gone"
    );
    assert!(read(&home.path("bin/calls")).contains("config reload"));
}

#[test]
fn implode_asks_first_and_leaves_a_build() {
    let home = Home::new();
    // Without a terminal to ask on, nothing goes.
    let output = home.run(Path::new(env!("CARGO_BIN_EXE_corex")), &["implode"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("corex implode --yes"));
    assert!(home.path("state/corex/drafts.json").exists());

    let output = home.run(Path::new(env!("CARGO_BIN_EXE_corex")), &["implode", "-y"]);
    assert!(output.status.success(), "{output:?}");
    assert!(!home.path("state/corex").exists());
    assert!(
        Path::new(env!("CARGO_BIN_EXE_corex")).exists(),
        "a build stays"
    );
}

#[test]
fn implode_leaves_homebrews_corex_to_homebrew() {
    let home = Home::new();
    let corex = home.copy_corex("brew/Cellar/corex/0.1.0/bin/corex");
    let link = home.path("bin/corex");
    std::os::unix::fs::symlink(&corex, &link).unwrap();
    let output = home.run(&link, &["implode", "--yes"]);
    assert!(output.status.success(), "{output:?}");
    assert!(corex.exists() && link.is_symlink(), "Homebrew's files stay");
    assert!(!home.path("state/corex").exists());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("brew uninstall jong-kyung/tap/corex"),
        "{stdout}"
    );
}

#[test]
fn implode_takes_xdg_directories_that_are_one() {
    let home = Home::new();
    for file in ["shared/corex/config.toml", "shared/corex/drafts.json"] {
        std::fs::create_dir_all(home.path(file).parent().unwrap()).unwrap();
        std::fs::write(home.path(file), "").unwrap();
    }
    let corex = home.copy_corex("local/corex");
    let env = [
        ("XDG_CONFIG_HOME", "shared"),
        ("XDG_STATE_HOME", "shared"),
        ("XDG_CACHE_HOME", "shared"),
    ];
    let output = home.run_with(&corex, &["implode", "--yes"], &env);
    assert!(output.status.success(), "{output:?}");
    assert!(!home.path("shared/corex").exists() && !corex.exists());
}

#[test]
fn implode_leaves_a_build_wherever_cargo_put_it() {
    let home = Home::new();
    let corex = home.copy_corex("corex-build/debug/corex");
    std::fs::write(home.path("corex-build/debug/.cargo-lock"), "").unwrap();
    let output = home.run(&corex, &["implode", "--yes"]);
    assert!(output.status.success(), "{output:?}");
    assert!(corex.exists(), "a build stays");
    assert!(!home.path("state/corex").exists());
}

#[test]
fn install_keeps_the_permissions_of_rexs_configuration() {
    use std::os::unix::fs::PermissionsExt;
    let config = TempDir::new().unwrap();
    let bin = TempDir::new().unwrap();
    let rex = fake_rex(bin.path());
    let init = config.path().join("init.lua");
    std::fs::write(&init, "keep()\n").unwrap();
    std::fs::set_permissions(&init, std::fs::Permissions::from_mode(0o640)).unwrap();
    let output = corex(config.path(), &rex, &["install"]);
    assert!(output.status.success(), "{output:?}");
    let mode = |name: &str| {
        std::fs::metadata(config.path().join(name))
            .unwrap()
            .permissions()
            .mode()
            & 0o777
    };
    assert_eq!(mode("init.lua"), 0o640, "init.lua keeps its permissions");
    assert_eq!(
        mode("corex_open.lua"),
        0o644,
        "a new file gets the usual ones"
    );
}

#[test]
fn install_and_uninstall_write_through_a_linked_configuration() {
    let config = TempDir::new().unwrap();
    let dotfiles = TempDir::new().unwrap();
    let bin = TempDir::new().unwrap();
    let rex = fake_rex(bin.path());
    let source = dotfiles.path().join("init.lua");
    std::fs::write(&source, "keep()\n").unwrap();
    let init = config.path().join("init.lua");
    std::os::unix::fs::symlink(&source, &init).unwrap();

    let output = corex(config.path(), &rex, &["install"]);
    assert!(output.status.success(), "{output:?}");
    assert!(init.is_symlink(), "the link stays");
    assert_eq!(read(&source), "keep()\nrequire(\"corex\")\n");

    let output = corex(config.path(), &rex, &["uninstall"]);
    assert!(output.status.success(), "{output:?}");
    assert!(init.is_symlink(), "the link stays");
    assert_eq!(read(&source), "keep()\n");
}
