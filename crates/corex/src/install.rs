//! `corex install` and `corex uninstall`: the Rex action that opens and closes corex.
//!
//! Rex's `init.lua` requires `corex.lua`, which holds the reviewer's settings and is
//! written once, and which requires `corex_open.lua`, the action, written anew each
//! time with the path of this corex.

use std::io::{ErrorKind, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result};

const REQUIRE: &str = r#"require("corex")"#;
const SETTINGS: &str = "corex.lua";
const ACTION: &str = "corex_open.lua";
const SETTINGS_LUA: &str = include_str!("rex/corex.lua");
const ACTION_LUA: &str = include_str!("rex/corex_open.lua");

/// Rex's configuration file: `REX_CONFIG`, or `rex/init.lua` in the configuration
/// directory, as the Rex server reads it.
fn init_path() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("REX_CONFIG").filter(|path| !path.is_empty()) {
        return Ok(PathBuf::from(path));
    }
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|home| home.join(".config")))
        .context("Could not find the home directory.")?;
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

fn write(path: &Path, text: &str) -> Result<()> {
    std::fs::write(path, text).with_context(|| format!("Could not write {}", path.display()))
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

/// The path corex was run by, with no link followed, since a package manager's link
/// outlives the upgrades that move what it points at. macOS gives that path, but
/// Linux gives the file a link points at, so the path is found again from `argv[0]`
/// and `PATH`, and kept only when it leads to this very program.
fn invoked_path() -> Result<PathBuf> {
    let running = std::env::current_exe().context("Could not find the path of corex.")?;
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
    let directory = init.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(directory)
        .with_context(|| format!("Could not create {}", directory.display()))?;

    let action = beside(&init, ACTION);
    let header = "-- corex writes this file. Do not edit it. Your settings are in corex.lua.\n";
    let code = format!(
        "{header}local BIN = {}\n{ACTION_LUA}",
        quote(&bin.to_string_lossy())
    );
    write(&action, &code)?;
    println!("wrote {}", action.display());

    let settings = beside(&init, SETTINGS);
    if read(&settings)?.is_empty() {
        write(&settings, SETTINGS_LUA)?;
        println!("wrote {} with your settings", settings.display());
    } else {
        println!("kept your settings in {}", settings.display());
    }

    let mut text = read(&init)?;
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
    println!("Press shift+cmd+r, or run \"Toggle corex\" from the command palette, to open corex.");
    Ok(())
}

pub fn uninstall() -> Result<()> {
    remove_from_rex(&init_path()?)?;
    println!("removed the corex action, its key, and its settings from Rex");
    reload();
    Ok(())
}

/// Removes the line that requires corex first, so a failure never leaves Rex
/// requiring a file that is gone.
fn remove_from_rex(init: &Path) -> Result<()> {
    let text = read(init)?;
    if text.lines().any(is_require) {
        let kept: Vec<&str> = text.split('\n').filter(|line| !is_require(line)).collect();
        write(init, &kept.join("\n"))?;
    }
    for name in [SETTINGS, ACTION] {
        let path = beside(init, name);
        match std::fs::remove_file(&path) {
            Err(error) if error.kind() != ErrorKind::NotFound => {
                return Err(error).with_context(|| format!("Could not remove {}", path.display()));
            }
            _ => {}
        }
    }
    Ok(())
}

/// What installed the corex at `path`, as the command that removes it, when a package
/// manager did. `None` for a corex put in place by hand.
fn package_manager(path: &Path) -> Option<&'static str> {
    let cargo_bin = std::env::var_os("CARGO_HOME")
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|home| home.join(".cargo")))
        .map(|home| home.join("bin"));
    if path.components().any(|part| part.as_os_str() == "Cellar") {
        Some("brew uninstall corex")
    } else if cargo_bin.is_some_and(|bin| path.parent() == Some(bin.as_path())) {
        Some("cargo uninstall corex")
    } else {
        None
    }
}

/// Whether `path` is a build of corex in a Cargo target directory, such as
/// `target/debug/corex`.
fn is_build(path: &Path) -> bool {
    let profile = path.parent().and_then(Path::file_name);
    matches!(profile, Some(name) if name == "debug" || name == "release")
        && path
            .ancestors()
            .any(|ancestor| ancestor.file_name() == Some("target".as_ref()))
}

/// Removes corex from Rex and everything corex keeps, and corex itself when nothing
/// else installed it, after the reviewer types `boom`, or at once with `yes`.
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
    let directories: Vec<(&str, PathBuf)> = [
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
    .collect();
    let invoked = invoked_path()?;
    let running = std::fs::canonicalize(&invoked).unwrap_or_else(|_| invoked.clone());
    let manager = package_manager(&running).or_else(|| package_manager(&invoked));
    let build = is_build(&running);
    let remove_binary = manager.is_none() && !build;

    println!("corex implode removes:");
    if in_rex {
        println!("  the corex action in Rex, beside {}", init.display());
    }
    for (what, directory) in &directories {
        println!("  {what}: {}", directory.display());
    }
    if remove_binary {
        println!("  corex: {}", running.display());
        if invoked != running {
            println!("  its link: {}", invoked.display());
        }
    }
    if let Some(command) = manager {
        println!("corex itself stays, since a package manager installed it: {command}");
    } else if build {
        println!(
            "corex itself stays, since it is a build: {}",
            running.display()
        );
    }
    if !yes {
        if !std::io::stdin().is_terminal() {
            anyhow::bail!(
                "Nothing was removed. Run `corex implode --yes` to remove it all without asking."
            );
        }
        print!("Type boom to remove them, or anything else to cancel: ");
        std::io::stdout().flush()?;
        let mut answer = String::new();
        std::io::stdin().read_line(&mut answer)?;
        if answer.trim() != "boom" {
            println!("Cancelled. Nothing was removed.");
            return Ok(());
        }
    }

    if in_rex {
        remove_from_rex(&init)?;
        reload();
    }
    for (_, directory) in &directories {
        std::fs::remove_dir_all(directory)
            .with_context(|| format!("Could not remove {}", directory.display()))?;
    }
    if remove_binary {
        if invoked != running && invoked.is_symlink() {
            std::fs::remove_file(&invoked)
                .with_context(|| format!("Could not remove {}", invoked.display()))?;
        }
        std::fs::remove_file(&running)
            .with_context(|| format!("Could not remove {}", running.display()))?;
    }
    println!("corex is gone.");
    if let Some(command) = manager {
        println!("Run `{command}` to remove corex itself.");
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
            String::from_utf8_lossy(&output.stderr).trim()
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
    fn tells_what_installed_corex() {
        use std::path::Path;
        assert_eq!(
            super::package_manager(Path::new("/opt/homebrew/Cellar/corex/0.1.0/bin/corex")),
            Some("brew uninstall corex")
        );
        assert_eq!(
            super::package_manager(Path::new("/usr/local/bin/corex")),
            None
        );
        assert!(super::is_build(Path::new("/src/corex/target/debug/corex")));
        assert!(super::is_build(Path::new(
            "/src/target/aarch64-apple-darwin/release/corex"
        )));
        assert!(!super::is_build(Path::new("/home/me/target/bin/corex")));
    }

    #[test]
    fn finds_the_require_line() {
        assert!(is_require(r#"  require("corex")  "#));
        assert!(is_require(r#"require("corex") -- review"#));
        assert!(!is_require(r#"require("corex_open")"#));
        assert!(!is_require(r#"-- require("corex")"#));
    }
}
