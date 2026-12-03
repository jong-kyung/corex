//! Rex's command line: where `rex` is, and the actions rexview runs with it to paste the
//! comments into an agent's terminal.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use serde_json::{Value, json};

const SEND: &str = include_str!("rex/send.lua");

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

/// An agent's terminal in Rex: its block, and the agent's name.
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

/// Pastes `text` into the agent's terminal, for the reviewer to send.
pub fn send(to: &AgentTerminal, text: &str) -> Result<()> {
    run("rexview_send", &json!({ "block": to.block, "text": text }))?;
    Ok(())
}

/// Runs an action of the script, which `rex do` takes only from a file, under a name
/// nobody can guess or have made first.
fn run(action: &str, args: &Value) -> Result<Value> {
    let mut script = tempfile::Builder::new()
        .prefix("rexview-send-")
        .suffix(".lua")
        .tempfile()?;
    script.write_all(SEND.as_bytes())?;
    script.flush()?;
    let mut child = Command::new(program())
        .arg("do")
        .arg(script.path())
        .args(["--action", action, "--args", "-"])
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
