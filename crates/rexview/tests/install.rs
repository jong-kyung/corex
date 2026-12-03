//! `rexview install` and `rexview uninstall` against a Rex configuration in a temporary
//! directory, with a stand-in for `rex` that logs how it was called.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Output};

use tempfile::TempDir;

/// The line that marks a skill as rexview's.
const OURS: &str = "<!-- \"rexview install\" wrote this skill. -->";

fn rexview(config: &Path, rex: &Path, args: &[&str]) -> Output {
    rexview_with_init(&config.join("init.lua"), rex, args)
}

fn sandbox_agents(command: &mut Command, directory: &Path) {
    command.env("HOME", directory.join("home"));
    command.env("XDG_CONFIG_HOME", directory.join("home/.config"));
    for (variable, agent) in [
        ("PI_CODING_AGENT_DIR", "pi"),
        ("CLAUDE_CONFIG_DIR", "claude"),
        ("CODEX_HOME", "codex"),
    ] {
        command.env(variable, directory.join(agent));
    }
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

    let output = rexview(config.path(), &rex, &["install"]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        read(&init),
        "rex.bind(\"cmd+d\", \"pane.split\")\nrequire(\"rexview\")\n"
    );
    let action = read(&config.path().join("rexview_open.lua"));
    let line = format!("local BIN = \"{}\"\n", env!("CARGO_BIN_EXE_rexview"));
    assert!(action.contains(&line), "{action}");
    assert!(read(&bin.path().join("calls")).contains("config reload"));

    // A second install writes the action anew but keeps the settings and the one line.
    let settings = config.path().join("rexview.lua");
    let edited = read(&settings).replace("-- placement = \"overlay\"", "placement = \"tab\"");
    std::fs::write(&settings, &edited).unwrap();
    // An older install's action, which rexview wrote, so a new one replaces it.
    std::fs::write(
        config.path().join("rexview_open.lua"),
        "-- rexview writes this file. Do not edit it.\nlocal BIN = \"/old/rexview\"\n",
    )
    .unwrap();
    let output = rexview(config.path(), &rex, &["install"]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(read(&settings), edited);
    assert!(read(&config.path().join("rexview_open.lua")).contains(&line));
    assert_eq!(read(&init).matches("require(\"rexview\")").count(), 1);

    let output = rexview(config.path(), &rex, &["uninstall"]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(read(&init), "rex.bind(\"cmd+d\", \"pane.split\")\n");
    assert!(!settings.exists());
    assert!(!config.path().join("rexview_open.lua").exists());
}

/// Runs rexview with `REX_CONFIG` at `init` itself.
fn rexview_with_init(init: &Path, rex: &Path, args: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_rexview"));
    command
        .args(args)
        .env("REX_CONFIG", init)
        .env("REXVIEW_REX_PATH", rex);
    sandbox_agents(&mut command, &init.with_file_name("agents"));
    command.output().unwrap()
}

#[test]
fn install_refuses_a_rex_config_that_names_rexviews_own_files() {
    let config = TempDir::new().unwrap();
    let bin = TempDir::new().unwrap();
    let rex = fake_rex(bin.path());
    for name in ["rexview.lua", "rexview_open.lua"] {
        let init = config.path().join(name);
        std::fs::write(&init, "rex.bind(\"cmd+d\", \"pane.split\")\n").unwrap();
        let output = rexview_with_init(&init, &rex, &["install"]);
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
fn install_and_uninstall_leave_files_that_arent_rexviews() {
    let config = TempDir::new().unwrap();
    let bin = TempDir::new().unwrap();
    let rex = fake_rex(bin.path());
    let mine = "-- my own action\n";
    std::fs::write(config.path().join("rexview_open.lua"), mine).unwrap();
    std::fs::write(config.path().join("init.lua"), "keep()\n").unwrap();
    let output = rexview(config.path(), &rex, &["install"]);
    assert!(!output.status.success(), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("isn't rexview's"),
        "{output:?}"
    );
    assert_eq!(read(&config.path().join("rexview_open.lua")), mine);
    assert_eq!(
        read(&config.path().join("init.lua")),
        "keep()\n",
        "nothing written"
    );
    assert!(!config.path().join("rexview.lua").exists());

    // Settings someone else wrote stay on uninstall too.
    std::fs::write(config.path().join("rexview.lua"), "-- my settings\n").unwrap();
    std::fs::write(
        config.path().join("init.lua"),
        "keep()\nrequire(\"rexview\")\n",
    )
    .unwrap();
    let output = rexview(config.path(), &rex, &["uninstall"]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(read(&config.path().join("init.lua")), "keep()\n");
    assert_eq!(read(&config.path().join("rexview.lua")), "-- my settings\n");
    assert_eq!(read(&config.path().join("rexview_open.lua")), mine);
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("isn't rexview's"),
        "{output:?}"
    );
}

#[test]
fn install_says_how_to_reload_when_rex_cannot() {
    let config = TempDir::new().unwrap();
    let output = rexview(config.path(), Path::new("/nonexistent/rex"), &["install"]);
    assert!(output.status.success(), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("rex config reload"), "{stderr}");
    assert_eq!(
        read(&config.path().join("init.lua")),
        "require(\"rexview\")\n"
    );
}

#[test]
fn install_keeps_the_link_rexview_was_run_by() {
    let config = TempDir::new().unwrap();
    let bin = TempDir::new().unwrap();
    let rex = fake_rex(bin.path());
    let link = bin.path().join("rexview");
    std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_rexview"), &link).unwrap();
    let line = format!("local BIN = \"{}\"\n", link.display());

    // Run by its path, and found on PATH.
    let mut command = Command::new(&link);
    command
        .arg("install")
        .env("REX_CONFIG", config.path().join("init.lua"))
        .env("REXVIEW_REX_PATH", &rex);
    sandbox_agents(&mut command, &config.path().join("agents"));
    let output = command.output().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(read(&config.path().join("rexview_open.lua")).contains(&line));
    std::fs::remove_file(config.path().join("rexview_open.lua")).unwrap();
    let path = format!(
        "{}:{}",
        bin.path().display(),
        std::env::var("PATH").unwrap()
    );
    let mut command = Command::new("rexview");
    command
        .arg("install")
        .env("PATH", path)
        .env("REX_CONFIG", config.path().join("init.lua"))
        .env("REXVIEW_REX_PATH", &rex);
    sandbox_agents(&mut command, &config.path().join("agents"));
    let output = command.output().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(read(&config.path().join("rexview_open.lua")).contains(&line));
}

#[test]
fn arguments_needn_t_be_utf8() {
    use std::os::unix::ffi::OsStrExt;
    let name = std::ffi::OsStr::from_bytes(b"walk\xff.json");
    let output = Command::new(env!("CARGO_BIN_EXE_rexview"))
        .arg("--walkthrough-file")
        .arg(name)
        .current_dir(std::env::temp_dir())
        .output()
        .unwrap();
    // rexview fails on the missing file or repository, but doesn't panic.
    assert_eq!(output.status.code(), Some(1), "{output:?}");
}

/// A home for `rexview implode` with rexview's settings, state, and cache, an install in
/// Rex, and every variable that names them pointing inside it.
struct Home {
    dir: TempDir,
}

impl Home {
    fn new() -> Self {
        let dir = TempDir::new().unwrap();
        for file in [
            "config/rexview/config.jsonc",
            "state/rexview/drafts.json",
            "cache/rexview/walkthroughs/w.json",
            "rex/rexview.lua",
            "rex/rexview_open.lua",
        ] {
            let path = dir.path().join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "").unwrap();
        }
        std::fs::write(
            dir.path().join("rex/init.lua"),
            "keep()\nrequire(\"rexview\")\n",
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
            .env("REXVIEW_REX_PATH", fake_rex(&self.path("bin")))
            .env_remove("PI_CODING_AGENT_DIR")
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("CODEX_HOME")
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

    /// A copy of rexview at `path`, as an install put in place by hand.
    fn copy_rexview(&self, path: &str) -> std::path::PathBuf {
        let copy = self.path(path);
        std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
        std::fs::copy(env!("CARGO_BIN_EXE_rexview"), &copy).unwrap();
        copy
    }
}

#[test]
fn implode_removes_rexview_and_everything_it_keeps() {
    let home = Home::new();
    let rexview = home.copy_rexview("local/rexview");
    let link = home.path("bin/rexview");
    std::os::unix::fs::symlink(&rexview, &link).unwrap();
    let skill = home.path("home/.agents/skills/rexview");
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(skill.join("SKILL.md"), OURS).unwrap();
    std::fs::create_dir_all(home.path("home/.claude/skills")).unwrap();
    std::os::unix::fs::symlink(&skill, home.path("home/.claude/skills/rexview")).unwrap();

    let output = home.run(&link, &["implode", "--yes"]);
    assert!(output.status.success(), "{output:?}");
    for gone in [
        "config/rexview",
        "state/rexview",
        "cache/rexview",
        "rex/rexview.lua",
        "rex/rexview_open.lua",
        "home/.agents/skills/rexview",
        "home/.claude/skills/rexview",
    ] {
        assert!(!home.path(gone).exists(), "{gone} is gone");
    }
    assert_eq!(read(&home.path("rex/init.lua")), "keep()\n");
    assert!(
        !rexview.exists() && !link.is_symlink(),
        "rexview and its link are gone"
    );
    assert!(read(&home.path("bin/calls")).contains("config reload"));
}

#[test]
fn implode_asks_first_and_leaves_a_build() {
    let home = Home::new();
    // Without a terminal to ask on, nothing goes.
    let output = home.run(Path::new(env!("CARGO_BIN_EXE_rexview")), &["implode"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("rexview implode --yes"));
    assert!(home.path("state/rexview/drafts.json").exists());

    let output = home.run(Path::new(env!("CARGO_BIN_EXE_rexview")), &["implode", "-y"]);
    assert!(output.status.success(), "{output:?}");
    assert!(!home.path("state/rexview").exists());
    assert!(
        Path::new(env!("CARGO_BIN_EXE_rexview")).exists(),
        "a build stays"
    );
}

#[test]
fn implode_leaves_homebrews_rexview_to_homebrew() {
    let home = Home::new();
    let rexview = home.copy_rexview("brew/Cellar/rexview/0.1.0/bin/rexview");
    let link = home.path("bin/rexview");
    std::os::unix::fs::symlink(&rexview, &link).unwrap();
    let output = home.run(&link, &["implode", "--yes"]);
    assert!(output.status.success(), "{output:?}");
    assert!(
        rexview.exists() && link.is_symlink(),
        "Homebrew's files stay"
    );
    assert!(!home.path("state/rexview").exists());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("brew uninstall jong-kyung/tap/rexview"),
        "{stdout}"
    );
}

#[test]
fn implode_takes_xdg_directories_that_are_one() {
    let home = Home::new();
    for file in ["shared/rexview/config.jsonc", "shared/rexview/drafts.json"] {
        std::fs::create_dir_all(home.path(file).parent().unwrap()).unwrap();
        std::fs::write(home.path(file), "").unwrap();
    }
    let rexview = home.copy_rexview("local/rexview");
    let env = [
        ("XDG_CONFIG_HOME", "shared"),
        ("XDG_STATE_HOME", "shared"),
        ("XDG_CACHE_HOME", "shared"),
    ];
    let output = home.run_with(&rexview, &["implode", "--yes"], &env);
    assert!(output.status.success(), "{output:?}");
    assert!(!home.path("shared/rexview").exists() && !rexview.exists());
}

#[test]
fn implode_leaves_a_build_wherever_cargo_put_it() {
    let home = Home::new();
    let rexview = home.copy_rexview("rexview-build/debug/rexview");
    std::fs::write(home.path("rexview-build/debug/.cargo-lock"), "").unwrap();
    let output = home.run(&rexview, &["implode", "--yes"]);
    assert!(output.status.success(), "{output:?}");
    assert!(rexview.exists(), "a build stays");
    assert!(!home.path("state/rexview").exists());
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
    let output = rexview(config.path(), &rex, &["install"]);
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
        mode("rexview_open.lua"),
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

    let output = rexview(config.path(), &rex, &["install"]);
    assert!(output.status.success(), "{output:?}");
    assert!(init.is_symlink(), "the link stays");
    assert_eq!(read(&source), "keep()\nrequire(\"rexview\")\n");

    let output = rexview(config.path(), &rex, &["uninstall"]);
    assert!(output.status.success(), "{output:?}");
    assert!(init.is_symlink(), "the link stays");
    assert_eq!(read(&source), "keep()\n");
}

#[test]
fn install_writes_nothing_when_it_cant_read_rexs_configuration() {
    let config = TempDir::new().unwrap();
    let bin = TempDir::new().unwrap();
    let rex = fake_rex(bin.path());
    std::fs::create_dir(config.path().join("init.lua")).unwrap();
    let output = rexview(config.path(), &rex, &["install"]);
    assert!(!output.status.success(), "{output:?}");
    assert!(!config.path().join("rexview_open.lua").exists());
    assert!(!config.path().join("rexview.lua").exists());
}

#[test]
fn install_keeps_a_link_whose_file_is_gone_and_says_so() {
    let config = TempDir::new().unwrap();
    let bin = TempDir::new().unwrap();
    let rex = fake_rex(bin.path());
    let dotfiles = TempDir::new().unwrap();
    let target = dotfiles.path().join("init.lua");
    let init = config.path().join("init.lua");
    std::os::unix::fs::symlink(&target, &init).unwrap();
    let output = rexview(config.path(), &rex, &["install"]);
    assert!(!output.status.success(), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("doesn't exist"),
        "{output:?}"
    );
    assert!(init.is_symlink(), "the link stays");
    assert!(!target.exists());
    assert!(!config.path().join("rexview_open.lua").exists());
}

#[test]
fn install_offers_the_skill_only_in_a_terminal_keeps_its_own_up_to_date_and_uninstall_keeps_it_without_rex()
 {
    let config = TempDir::new().unwrap();
    let bin = TempDir::new().unwrap();
    let rex = fake_rex(bin.path());
    let agents = config.path().join("agents");
    for agent in ["pi", "claude"] {
        std::fs::create_dir_all(agents.join(agent)).unwrap();
    }
    let output = rexview(config.path(), &rex, &["install"]);
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains(
            "Run rexview skill in a terminal to add the rexview skill for Pi and Claude Code,"
        ),
        "{stdout}"
    );
    let shared = agents.join("home/.agents/skills/rexview");
    assert!(!shared.exists() && !agents.join("codex").exists());

    std::fs::create_dir_all(&shared).unwrap();
    std::fs::write(shared.join("SKILL.md"), OURS).unwrap();
    let output = rexview(config.path(), &rex, &["install"]);
    assert!(output.status.success(), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stdout).contains("updated the rexview skill in"));
    let skill = read(&shared.join("SKILL.md"));
    assert!(skill.starts_with("---\nname: rexview\n") && skill.contains("rex do rexview_open"));
    let link = agents.join("claude/skills/rexview");
    assert_eq!(std::fs::read_link(&link).unwrap(), shared);

    let output = rexview(config.path(), &rex, &["uninstall"]);
    assert!(output.status.success(), "{output:?}");
    let skill = read(&shared.join("SKILL.md"));
    assert!(
        skill.contains("--walkthrough-file") && !skill.contains("rex do"),
        "{skill}"
    );
    assert!(link.is_symlink());

    std::fs::write(shared.join("notes.md"), "").unwrap();
    let output = rexview(config.path(), &rex, &["skill", "--remove"]);
    assert!(output.status.success(), "{output:?}");
    assert!(!shared.join("SKILL.md").exists() && shared.join("notes.md").exists());
    assert!(!link.is_symlink());
}

#[test]
fn the_skill_command_keeps_the_skill_to_rex_when_rexview_is_there_and_writes_the_settings_once() {
    let config = TempDir::new().unwrap();
    let bin = TempDir::new().unwrap();
    let rex = fake_rex(bin.path());
    let agents = config.path().join("agents");
    std::fs::create_dir_all(agents.join("pi")).unwrap();
    let shared = agents.join("home/.agents/skills/rexview");
    std::fs::create_dir_all(&shared).unwrap();
    std::fs::write(shared.join("SKILL.md"), OURS).unwrap();

    let output = rexview(config.path(), &rex, &["skill"]);
    assert!(output.status.success(), "{output:?}");
    let skill = read(&shared.join("SKILL.md"));
    assert!(
        skill.contains("rexview --walkthrough-file") && !skill.contains("rex do"),
        "{skill}"
    );
    let settings = agents.join("home/.config/rexview/config.jsonc");
    assert!(read(&settings).contains("\"$schema\""));

    std::fs::write(&settings, "{}").unwrap();
    assert!(rexview(config.path(), &rex, &["install"]).status.success());
    assert!(rexview(config.path(), &rex, &["skill"]).status.success());
    assert!(read(&shared.join("SKILL.md")).contains("rex do rexview_open"));
    assert_eq!(read(&settings), "{}");
}

#[test]
fn install_leaves_a_skill_of_the_same_name_that_isnt_rexviews() {
    let config = TempDir::new().unwrap();
    let bin = TempDir::new().unwrap();
    let rex = fake_rex(bin.path());
    let agents = config.path().join("agents");
    let shared = agents.join("home/.agents/skills/rexview");
    let link = agents.join("claude/skills/rexview");
    std::fs::create_dir_all(&shared).unwrap();
    std::fs::create_dir_all(&link).unwrap();
    std::fs::write(shared.join("SKILL.md"), "theirs").unwrap();
    let output = rexview(config.path(), &rex, &["install"]);
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains(&format!(
            "left {}, which isn't rexview's",
            shared.join("SKILL.md").display()
        )),
        "{stdout}"
    );
    assert_eq!(read(&shared.join("SKILL.md")), "theirs");

    std::fs::write(shared.join("SKILL.md"), OURS).unwrap();
    let output = rexview(config.path(), &rex, &["install"]);
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains(&format!("left {}, which isn't rexview's", link.display())),
        "{stdout}"
    );
    assert!(link.is_dir() && !link.is_symlink());
}

#[test]
fn a_skill_reached_through_claude_codes_skills_is_linked_and_removed_once() {
    let config = TempDir::new().unwrap();
    let bin = TempDir::new().unwrap();
    let rex = fake_rex(bin.path());
    let agents = config.path().join("agents");
    let shared = agents.join("home/.agents/skills");
    std::fs::create_dir_all(shared.join("rexview")).unwrap();
    std::fs::create_dir(agents.join("claude")).unwrap();
    std::os::unix::fs::symlink(&shared, agents.join("claude/skills")).unwrap();
    std::fs::write(shared.join("rexview/SKILL.md"), OURS).unwrap();
    let output = rexview(config.path(), &rex, &["install"]);
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        !stdout.contains("linked") && !stdout.contains("isn't rexview's"),
        "{stdout}"
    );
    let output = rexview(config.path(), &rex, &["skill", "--remove"]);
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(!stdout.contains("claude"), "{stdout}");
    assert!(!shared.join("rexview").exists() && agents.join("claude/skills").is_symlink());
}

#[test]
fn the_skill_command_leaves_a_settings_link_whose_file_is_gone() {
    let config = TempDir::new().unwrap();
    let bin = TempDir::new().unwrap();
    let rex = fake_rex(bin.path());
    let directory = config.path().join("agents/home/.config/rexview");
    std::fs::create_dir_all(&directory).unwrap();
    let settings = directory.join("config.jsonc");
    std::os::unix::fs::symlink(config.path().join("dotfiles/config.jsonc"), &settings).unwrap();
    let output = rexview(config.path(), &rex, &["skill"]);
    assert!(output.status.success(), "{output:?}");
    assert!(settings.is_symlink());
}
