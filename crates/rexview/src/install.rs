//! `rexview install` and `rexview uninstall`: the Rex actions that open and close rexview,
//! and the skill that has an agent open its walkthroughs in rexview.
//!
//! Rex's `init.lua` requires `rexview.lua`, which holds the reviewer's settings and is
//! written once, and which requires `rexview_open.lua`, the actions, written anew each
//! time with the path of this rexview.

use std::io::{ErrorKind, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::agent::Agent;

const REQUIRE: &str = r#"require("rexview")"#;
const SETTINGS: &str = "rexview.lua";
const ACTION: &str = "rexview_open.lua";
const SETTINGS_LUA: &str = include_str!("rex/rexview.lua");
const ACTION_LUA: &str = include_str!("rex/rexview_open.lua");
/// How the files rexview writes start, which tells them from files someone else wrote.
const SETTINGS_MARK: &str = "-- \"rexview install\" wrote this file.";
const ACTION_MARK: &str = "-- rexview writes this file.";
const SKILL: &str = include_str!("skill/SKILL.md");
const SKILL_MARK: &str = "<!-- \"rexview install\" wrote this skill.";

fn directory(variable: &str, default: &str) -> Option<PathBuf> {
    std::env::var_os(variable)
        .filter(|directory| !directory.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|home| home.join(default)))
}

fn agents() -> Vec<(Agent, PathBuf)> {
    [
        (Agent::Pi, directory("PI_CODING_AGENT_DIR", ".pi/agent")),
        (Agent::Claude, directory("CLAUDE_CONFIG_DIR", ".claude")),
        (Agent::Codex, directory("CODEX_HOME", ".codex")),
    ]
    .into_iter()
    .filter_map(|(agent, directory)| Some((agent, directory?)))
    .collect()
}

fn skill_in(directory: &Path) -> PathBuf {
    directory.join("skills/rexview/SKILL.md")
}

/// Rex's configuration file: `REX_CONFIG`, or `rex/init.lua` in the configuration
/// directory, as the Rex server reads it.
fn init_path() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("REX_CONFIG").filter(|path| !path.is_empty()) {
        return Ok(PathBuf::from(path));
    }
    let base =
        directory("XDG_CONFIG_HOME", ".config").context("Could not find the home directory.")?;
    Ok(base.join("rex").join("init.lua"))
}

fn beside(init: &Path, name: &str) -> PathBuf {
    init.parent().unwrap_or(Path::new(".")).join(name)
}

/// The text of `path`, or nothing when it doesn't exist.
fn read(path: &Path) -> Result<String> {
    match std::fs::read_to_string(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(String::new()),
        read => read.with_context(|| format!("Could not read {}", path.display())),
    }
}

/// Writes `text` to `path` through a temporary file beside it, so a failure can't leave
/// Rex's configuration half written. A link, such as one into a dotfiles repository,
/// stays a link, and the file it leads to is the one written.
fn write(path: &Path, text: &str) -> Result<()> {
    let failed = || format!("Could not write {}", path.display());
    let linked = std::fs::canonicalize(path).ok();
    let path = linked.as_deref().unwrap_or(path);
    let directory = path.parent().unwrap_or(Path::new("."));
    let mut staged = tempfile::NamedTempFile::new_in(directory).with_context(failed)?;
    staged.write_all(text.as_bytes()).with_context(failed)?;
    // The file keeps its permissions, and a new one gets the usual ones rather than
    // the temporary file's private ones.
    let permissions = std::fs::metadata(path)
        .map(|metadata| metadata.permissions())
        .unwrap_or_else(|_| std::os::unix::fs::PermissionsExt::from_mode(0o644));
    staged
        .as_file()
        .set_permissions(permissions)
        .with_context(failed)?;
    staged.persist(path).with_context(failed)?;
    Ok(())
}

/// Whether the file at `path`, which has `text`, is missing or rexview's, by `mark`.
fn ours(text: &str, mark: &str) -> bool {
    text.is_empty() || text.starts_with(mark)
}

/// Lua's quoting by hand, since Lua 5.1 has no escapes such as `\u{200b}`.
fn quote(text: &str) -> String {
    let mut quoted = String::from("\"");
    for character in text.chars() {
        match character {
            '\\' => quoted.push_str("\\\\"),
            '"' => quoted.push_str("\\\""),
            '\n' => quoted.push_str("\\n"),
            '\r' => quoted.push_str("\\r"),
            '\0' => quoted.push_str("\\0"),
            character => quoted.push(character),
        }
    }
    quoted.push('"');
    quoted
}

fn is_require(line: &str) -> bool {
    let line = line.trim();
    line == REQUIRE || line.starts_with(&format!("{REQUIRE} --"))
}

/// The path rexview was run by, with no link followed, since a package manager's link
/// outlives the upgrades that move what it points at. macOS gives that path, but
/// Linux gives the file a link points at, so the path is found again from `argv[0]`
/// and `PATH`, and kept only when it leads to this very program.
fn invoked_path() -> Result<PathBuf> {
    let running = std::env::current_exe().context("Could not find the path of rexview.")?;
    let same =
        |path: &Path| std::fs::canonicalize(path).ok() == std::fs::canonicalize(&running).ok();
    let Some(first) = std::env::args_os().next().map(PathBuf::from) else {
        return Ok(running);
    };
    let found = if first.components().count() > 1 {
        std::path::absolute(&first).ok()
    } else {
        std::env::var_os("PATH").and_then(|paths| {
            std::env::split_paths(&paths)
                .map(|directory| directory.join(&first))
                .find(|path| path.is_file())
                .and_then(|path| std::path::absolute(path).ok())
        })
    };
    Ok(found.filter(|path| same(path)).unwrap_or(running))
}

pub fn install() -> Result<()> {
    let bin = invoked_path()?;
    let init = init_path()?;
    // Everything is checked before anything is written.
    if init
        .file_name()
        .is_some_and(|name| name == SETTINGS || name == ACTION)
    {
        bail!(
            "REX_CONFIG names {}, which rexview install writes itself. Point REX_CONFIG at Rex's own configuration file.",
            init.display()
        );
    }
    let action = beside(&init, ACTION);
    let settings = beside(&init, SETTINGS);
    // Writing to a link whose file is gone would replace the link with a file.
    for path in [&init, &settings, &action] {
        if let Ok(target) = std::fs::read_link(path)
            && !path.exists()
        {
            bail!(
                "{} is a link to {}, which doesn't exist. Restore the file or remove the link, then run rexview install again.",
                path.display(),
                target.display()
            );
        }
    }
    let mut text = read(&init)?;
    let has_settings = !read(&settings)?.is_empty();
    if !ours(&read(&action)?, ACTION_MARK) {
        bail!(
            "{} isn't rexview's, so rexview install leaves it and stops. Move it, then run rexview install again.",
            action.display()
        );
    }
    let directory = init.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(directory)
        .with_context(|| format!("Could not create {}", directory.display()))?;

    let header = format!("{ACTION_MARK} Do not edit it. Your settings are in rexview.lua.\n");
    let code = format!(
        "{header}local BIN = {}\n{ACTION_LUA}",
        quote(&bin.to_string_lossy())
    );
    write(&action, &code)?;
    println!("wrote {}", action.display());

    if !has_settings {
        write(&settings, SETTINGS_LUA)?;
        println!("wrote {} with your settings", settings.display());
    } else {
        println!("kept your settings in {}", settings.display());
    }

    if !text.lines().any(is_require) {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(REQUIRE);
        text.push('\n');
        write(&init, &text)?;
        println!("added {REQUIRE} to {}", init.display());
    }
    reload();
    println!(
        "Press shift+cmd+r, or run \"Toggle rexview\" from the command palette, to open rexview."
    );
    install_skills()
}

fn and_list(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [first, second] => format!("{first} and {second}"),
        [rest @ .., last] => format!("{}, and {last}", rest.join(", ")),
    }
}

/// Asks `question` and reads the answer, or nothing when the input ends.
fn ask(question: &str) -> Result<Option<String>> {
    print!("{question}");
    std::io::stdout().flush()?;
    let mut answer = String::new();
    match std::io::stdin().read_line(&mut answer)? {
        0 => Ok(None),
        _ => Ok(Some(answer.trim().to_owned())),
    }
}

fn our_skills() -> Result<Vec<(Agent, PathBuf)>> {
    let mut ours = Vec::new();
    for (agent, directory) in agents() {
        let path = skill_in(&directory);
        if read(&path)?.contains(SKILL_MARK) {
            ours.push((agent, path));
        }
    }
    Ok(ours)
}

fn install_skills() -> Result<()> {
    let mut missing = Vec::new();
    let installed = agents()
        .into_iter()
        .filter(|(_, settings)| settings.is_dir());
    for (agent, settings) in installed {
        let path = skill_in(&settings);
        let text = read(&path)?;
        if text.is_empty() {
            missing.push((agent, path));
        } else if text.contains(SKILL_MARK) {
            write(&path, SKILL)?;
            println!(
                "updated the rexview skill for {} in {}",
                agent.label(),
                path.display()
            );
        } else {
            println!("left {}, which isn't rexview's", path.display());
        }
    }
    if missing.is_empty() {
        return Ok(());
    }
    let names = and_list(
        &missing
            .iter()
            .map(|(agent, _)| agent.label())
            .collect::<Vec<_>>(),
    );
    if !std::io::stdin().is_terminal() {
        println!(
            "Run rexview install in a terminal to add the rexview skill for {names}, which opens their walkthroughs in rexview."
        );
        return Ok(());
    }
    let question = format!(
        "Add the rexview skill for {names}, which opens their walkthroughs in rexview? [Y/n] "
    );
    if !matches!(
        ask(&question)?.as_deref(),
        Some("" | "y" | "Y" | "yes" | "Yes")
    ) {
        println!("left {names} without the rexview skill");
        return Ok(());
    }
    for (agent, path) in missing {
        if let Some(directory) = path.parent() {
            std::fs::create_dir_all(directory)
                .with_context(|| format!("Could not create {}", directory.display()))?;
        }
        write(&path, SKILL)?;
        println!(
            "added the rexview skill for {} in {}",
            agent.label(),
            path.display()
        );
    }
    Ok(())
}

/// Removes the skills rexview wrote, and their directories unless something else is in
/// them. Agents that share one directory of skills share the skill too.
fn remove_skills(skills: &[(Agent, PathBuf)]) -> Result<()> {
    for (agent, path) in skills {
        match std::fs::remove_file(path) {
            Err(error) if error.kind() != ErrorKind::NotFound => {
                return Err(error).with_context(|| format!("Could not remove {}", path.display()));
            }
            _ => {}
        }
        if let Some(directory) = path.parent() {
            let _ = std::fs::remove_dir(directory);
        }
        println!(
            "removed the rexview skill for {} from {}",
            agent.label(),
            path.display()
        );
    }
    Ok(())
}

pub fn uninstall() -> Result<()> {
    for left in remove_from_rex(&init_path()?)? {
        println!("left {}, which isn't rexview's", left.display());
    }
    println!("removed the rexview actions, their key, and their settings from Rex");
    reload();
    remove_skills(&our_skills()?)
}

/// Removes the line that requires rexview first, so a failure never leaves Rex
/// requiring a file that is gone, and then rexview's files. A file of the same name that
/// isn't rexview's stays, and comes back in the list.
fn remove_from_rex(init: &Path) -> Result<Vec<PathBuf>> {
    let text = read(init)?;
    if text.lines().any(is_require) {
        let kept: Vec<&str> = text.split('\n').filter(|line| !is_require(line)).collect();
        write(init, &kept.join("\n"))?;
    }
    let mut left = Vec::new();
    for (name, mark) in [(SETTINGS, SETTINGS_MARK), (ACTION, ACTION_MARK)] {
        let path = beside(init, name);
        if !ours(&read(&path)?, mark) {
            left.push(path);
            continue;
        }
        match std::fs::remove_file(&path) {
            Err(error) if error.kind() != ErrorKind::NotFound => {
                return Err(error).with_context(|| format!("Could not remove {}", path.display()));
            }
            _ => {}
        }
    }
    Ok(left)
}

/// Whether `path` is a build of rexview, in a profile directory of Cargo's, such as
/// `target/debug`, which Cargo marks with a lock file whatever the directory is called.
fn is_build(path: &Path) -> bool {
    path.parent()
        .is_some_and(|profile| profile.join(".cargo-lock").exists())
}

/// The command that removes rexview when Homebrew installed it, which keeps its files in
/// a `Cellar`.
const BREW_UNINSTALL: &str = "brew uninstall jong-kyung/tap/rexview";

/// How the running rexview came to be where it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// A build in a Cargo profile directory.
    Build,
    /// Homebrew's, in its `Cellar`.
    Homebrew,
    /// Put in place by hand or by the install script.
    Direct,
}

/// The running rexview: the path it was run by, the file that path leads to, and where
/// that came from.
pub struct Running {
    pub invoked: PathBuf,
    pub file: PathBuf,
    pub origin: Origin,
}

pub fn running() -> Result<Running> {
    let invoked = invoked_path()?;
    let file = std::fs::canonicalize(&invoked).unwrap_or_else(|_| invoked.clone());
    let origin = if is_build(&file) {
        Origin::Build
    } else if file.components().any(|part| part.as_os_str() == "Cellar") {
        Origin::Homebrew
    } else {
        Origin::Direct
    };
    Ok(Running {
        invoked,
        file,
        origin,
    })
}

/// Removes rexview from Rex and everything rexview keeps, and rexview itself unless it is a
/// build or Homebrew's, after the reviewer types `boom`, or at once with `yes`.
pub fn implode(yes: bool) -> Result<()> {
    let init = init_path()?;
    let in_rex = read(&init)?.lines().any(is_require)
        || [SETTINGS, ACTION]
            .iter()
            .any(|name| beside(&init, name).exists());
    let directory = |file: Option<PathBuf>| {
        file.and_then(|file| file.parent().map(Path::to_path_buf))
            .filter(|directory| directory.exists())
    };
    let directories: Vec<(String, PathBuf)> = [
        ("settings", directory(crate::config::location())),
        (
            "viewed marks and pull request drafts not yet sent",
            directory(crate::tui::viewed::Viewed::default_store()),
        ),
        (
            "walkthroughs",
            directory(crate::generation::default_cache()),
        ),
    ]
    .into_iter()
    .filter_map(|(what, directory)| Some((what, directory?)))
    // The XDG directories may be one, which makes these one `rexview` directory.
    .fold(Vec::new(), |mut directories, (what, directory)| {
        match directories
            .iter_mut()
            .find(|(_, seen): &&mut (String, PathBuf)| *seen == directory)
        {
            Some((whats, _)) => *whats = format!("{whats}, and {what}"),
            None => directories.push((what.to_owned(), directory)),
        }
        directories
    });
    let skills = our_skills()?;
    let Running {
        invoked,
        file: running,
        origin,
    } = running()?;
    let (build, brewed) = (origin == Origin::Build, origin == Origin::Homebrew);

    println!("rexview implode removes:");
    if in_rex {
        println!("  the rexview actions in Rex, beside {}", init.display());
    }
    for (what, directory) in &directories {
        println!("  {what}: {}", directory.display());
    }
    for (agent, path) in &skills {
        println!(
            "  the rexview skill for {}: {}",
            agent.label(),
            path.display()
        );
    }
    if build {
        println!(
            "rexview itself stays, since it is a build: {}",
            running.display()
        );
    } else if brewed {
        println!("rexview itself stays for Homebrew to remove: {BREW_UNINSTALL}");
    } else {
        println!("  rexview: {}", running.display());
        if invoked != running {
            println!("  its link: {}", invoked.display());
        }
    }
    if !yes {
        if !std::io::stdin().is_terminal() {
            anyhow::bail!(
                "Nothing was removed. Run `rexview implode --yes` to remove it all without asking."
            );
        }
        if ask("Type boom to remove them, or anything else to cancel: ")?.as_deref() != Some("boom")
        {
            println!("Cancelled. Nothing was removed.");
            return Ok(());
        }
    }

    if in_rex {
        for left in remove_from_rex(&init)? {
            println!("left {}, which isn't rexview's", left.display());
        }
        reload();
    }
    for (_, directory) in &directories {
        std::fs::remove_dir_all(directory)
            .with_context(|| format!("Could not remove {}", directory.display()))?;
    }
    remove_skills(&skills)?;
    if !build && !brewed {
        if invoked != running && invoked.is_symlink() {
            std::fs::remove_file(&invoked)
                .with_context(|| format!("Could not remove {}", invoked.display()))?;
        }
        std::fs::remove_file(&running)
            .with_context(|| format!("Could not remove {}", running.display()))?;
    }
    println!("rexview is gone.");
    if brewed {
        println!("Run `{BREW_UNINSTALL}` to remove rexview itself.");
    }
    Ok(())
}

/// Asks Rex to read its configuration again, or says how to.
fn reload() {
    let reloaded = Command::new(crate::palette::program())
        .args(["config", "reload"])
        .output();
    match reloaded {
        Ok(output) if output.status.success() => println!("reloaded Rex's configuration"),
        Ok(output) => eprintln!(
            "Reload Rex's configuration yourself: rex config reload ({})",
            crate::tui::text::printable(String::from_utf8_lossy(&output.stderr).trim())
        ),
        Err(error) => {
            eprintln!("Reload Rex's configuration yourself: rex config reload ({error})")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{is_require, quote};

    #[test]
    fn quotes_for_lua() {
        assert_eq!(quote(r#"/a "b"\c"#), r#""/a \"b\"\\c""#);
        assert_eq!(quote("a\nb"), r#""a\nb""#);
    }

    #[test]
    fn tells_a_build_of_rexview() {
        let out = tempfile::tempdir().unwrap();
        let profile = out.path().join("rexview-build/debug");
        std::fs::create_dir_all(&profile).unwrap();
        assert!(!super::is_build(&profile.join("rexview")));
        std::fs::write(profile.join(".cargo-lock"), "").unwrap();
        assert!(super::is_build(&profile.join("rexview")));
    }

    #[test]
    fn finds_the_require_line() {
        assert!(is_require(r#"  require("rexview")  "#));
        assert!(is_require(r#"require("rexview") -- review"#));
        assert!(!is_require(r#"require("rexview_open")"#));
        assert!(!is_require(r#"-- require("rexview")"#));
    }
}
