use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use serde_json::{Value, json};

const ACTIONS: &str = include_str!("rex/actions.lua");

/// `rex`, from `REXVIEW_REX_PATH`, the directory Rex names, or `PATH`.
pub fn program() -> PathBuf {
    if let Some(path) = std::env::var_os("REXVIEW_REX_PATH").filter(|path| !path.is_empty()) {
        return PathBuf::from(path);
    }
    std::env::var_os("REX_BIN_DIR")
        .map(|dir| PathBuf::from(dir).join("rex"))
        .filter(|path| path.is_file())
        .unwrap_or_else(|| PathBuf::from("rex"))
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct AgentTerminal {
    pub block: String,
    pub agent: String,
}

/// The agents to send comments to: the one in the block rexview was opened `from`, or
/// else every one in the session that runs within `root`, apart from rexview's `own`
/// block.
pub fn agents(from: Option<&str>, root: &Path, own: &str) -> Result<Vec<AgentTerminal>> {
    let args = json!({ "from": from, "root": root, "own": own });
    // Lua's empty list comes back as an empty object.
    match run("rexview_agents", &args)? {
        found @ Value::Array(_) => Ok(serde_json::from_value(found)?),
        _ => Ok(Vec::new()),
    }
}

pub fn send(to: &AgentTerminal, text: &str) -> Result<()> {
    let text = pasteable(text);
    run("rexview_send", &json!({ "block": to.block, "text": text }))?;
    Ok(())
}

/// Focuses rexview's own block, zoomed to fill its window when `zoom` is set, and takes
/// the focus back for a moment from the block rexview was opened `from`.
pub fn focus(own: &str, from: Option<&str>, zoom: bool) -> Result<()> {
    run(
        "rexview_focus",
        &json!({ "block": own, "from": from, "zoom": zoom }),
    )?;
    Ok(())
}

/// The Rex block this rexview runs in, when it runs in Rex.
pub fn own_block() -> Option<String> {
    std::env::var("REX_BLOCK")
        .ok()
        .filter(|block| !block.is_empty())
}

pub fn open_review(cwd: &Path) -> Result<()> {
    let args: Option<Vec<String>> = std::env::args_os()
        .skip(1)
        .map(|arg| arg.into_string().ok())
        .collect();
    let Some(args) = args else {
        bail!("an argument isn't UTF-8");
    };
    let target: Vec<String> = args.iter().map(|arg| shell_quote(arg)).collect();
    let status = Command::new(program())
        .args(["do", "rexview_open", "--timeout", "10s"])
        .arg(format!("target={}", target.join(" ")))
        .arg(format!("cwd={}", cwd.display()))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    if !status.success() {
        bail!("Rex couldn't open rexview");
    }
    Ok(())
}

/// `word` as the action reads it with a shell's rules.
fn shell_quote(word: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_./:=@%+,#".contains(c);
    if !word.is_empty() && word.chars().all(plain) {
        word.to_owned()
    } else {
        format!("'{}'", word.replace('\'', "'\\''"))
    }
}

pub fn open_settings(path: &Path) -> Result<()> {
    #[derive(Deserialize)]
    struct Shown {
        block: String,
        opened: bool,
    }
    let program = std::env::current_exe()?;
    let shown: Shown = serde_json::from_value(run(
        "rexview_settings",
        &json!({ "program": program, "path": path }),
    )?)?;
    if !shown.opened {
        let focused = Command::new(self::program())
            .args(["focus", &shown.block])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()?;
        if !focused.success() {
            bail!("Rex couldn't show the settings");
        }
    }
    Ok(())
}

/// The text without terminal controls, as an escape in the reviewed code could end the
/// paste early and have the rest typed into the agent, Enter and all.
fn pasteable(text: &str) -> String {
    text.chars()
        .filter(|c| matches!(c, '\n' | '\t') || !c.is_control())
        .collect()
}

/// Runs an action of the script, which `rex do` takes only from a file, under a name
/// nobody can guess or have made first.
fn run(action: &str, args: &Value) -> Result<Value> {
    let mut script = tempfile::Builder::new()
        .prefix("rexview-actions-")
        .suffix(".lua")
        .tempfile()?;
    script.write_all(ACTIONS.as_bytes())?;
    script.flush()?;
    let mut child = Command::new(program())
        .arg("do")
        .arg(script.path())
        .args(["--action", action, "--args", "-", "--timeout", "10s"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("Could not run rex")?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(args.to_string().as_bytes())?;
    }
    let output = child.wait_with_output()?;
    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr);
        let first = error.lines().next().unwrap_or_default();
        bail!("{}", first.trim().trim_start_matches("Error: "));
    }
    Ok(serde_json::from_slice(&output.stdout).unwrap_or(Value::Null))
}

#[cfg(test)]
mod tests {
    use super::pasteable;

    #[test]
    fn a_paste_keeps_no_terminal_controls_to_end_it_early() {
        let code = "let end = \"\x1b[201~\";\r\n\techo \u{9b}201~done\x07";
        assert_eq!(pasteable(code), "let end = \"[201~\";\n\techo 201~done");
    }
}
