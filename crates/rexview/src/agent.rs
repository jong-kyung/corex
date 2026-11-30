//! Runs Codex, Claude Code, or Pi headless to answer one prompt with JSON, with tools
//! off, or Codex in a read-only sandbox, so the answer comes from the prompt.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Agent {
    // The default, as in Codiff.
    #[default]
    Codex,
    Claude,
    Pi,
}

impl Agent {
    /// How prompts and messages name the agent.
    pub fn label(self) -> &'static str {
        match self {
            Agent::Codex => "Codex",
            Agent::Claude => "Claude Code",
            Agent::Pi => "Pi",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Agent::Codex => "codex",
            Agent::Claude => "claude",
            Agent::Pi => "pi",
        }
    }

    /// The least time a walkthrough gets, since Claude and Codex can be slow to start
    /// and Pi slower still.
    pub fn minimum_timeout(self) -> Duration {
        match self {
            Agent::Codex | Agent::Claude => Duration::from_secs(90),
            Agent::Pi => Duration::from_secs(180),
        }
    }

    /// The effort levels the agent's CLI accepts.
    pub fn efforts(self) -> &'static [&'static str] {
        match self {
            Agent::Codex => &[
                "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
            ],
            Agent::Claude => &["low", "medium", "high", "xhigh", "max"],
            Agent::Pi => &["off", "minimal", "low", "medium", "high", "xhigh", "max"],
        }
    }
}

/// Which agent runs, and how.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub agent: Agent,
    /// `None` leaves the choice to the agent's CLI.
    pub model: Option<String>,
    /// Codex's `model_reasoning_effort`, Claude's `--effort`, or Pi's `--thinking`.
    pub effort: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    Waiting,
    Thinking,
    Writing,
}

/// Runs the agent in `root` until it answers, `timeout` passes, or `cancel` is set,
/// and returns the answer's JSON text.
pub fn run(
    settings: &Settings,
    root: &Path,
    prompt: &str,
    schema: &Value,
    timeout: Duration,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(Progress),
) -> Result<String> {
    let label = settings.agent.label();
    let mut command = Command::new(program(settings.agent));
    // Codex reads the schema from a file and writes its answer to one.
    let scratch = tempfile::tempdir()?;
    let answer_path = scratch.path().join("answer.json");
    let input = match settings.agent {
        Agent::Codex => {
            let schema_path = scratch.path().join("schema.json");
            std::fs::write(&schema_path, schema.to_string())?;
            command.arg("exec");
            if let Some(model) = &settings.model {
                command.args(["-m", model]);
            }
            if let Some(effort) = &settings.effort {
                command.args(["-c", &format!("model_reasoning_effort={effort:?}")]);
            }
            command.arg("--cd").arg(root);
            command.args(["--sandbox", "read-only", "--ephemeral", "--ignore-rules"]);
            command.args(["--color", "never", "--json", "--output-schema"]);
            command.arg(&schema_path).arg("--output-last-message");
            command.arg(&answer_path).arg("-");
            prompt.to_owned()
        }
        Agent::Claude => {
            command.args(["-p", "--output-format", "stream-json", "--verbose"]);
            command.args([
                "--include-partial-messages",
                "--json-schema",
                &schema.to_string(),
            ]);
            command.args(["--permission-mode", "dontAsk", "--no-session-persistence"]);
            command.args(["--tools", ""]);
            if let Some(model) = &settings.model {
                command.args(["--model", model]);
            }
            if let Some(effort) = &settings.effort {
                command.args(["--effort", effort]);
            }
            prompt.to_owned()
        }
        Agent::Pi => {
            command.args([
                "--print",
                "--no-session",
                "--no-skills",
                "--no-prompt-templates",
            ]);
            command.args(["--no-context-files", "--no-tools"]);
            if let Some(model) = &settings.model {
                command.args(["--model", model]);
            }
            if let Some(effort) = &settings.effort {
                command.args(["--thinking", effort]);
            }
            // Pi has no structured output, so the prompt asks for the schema instead.
            format!(
                "{prompt}\n\nYour final reply must be a single JSON object. Do not include any prose outside the JSON. Follow this JSON Schema exactly:\n{schema}"
            )
        }
    };
    let mut child = command
        .current_dir(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| match error.kind() {
            std::io::ErrorKind::NotFound => anyhow!(
                "{label} CLI was not found. Install it and check that `{} --version` works, or set {} to its path.",
                settings.agent.name(),
                path_variable(settings.agent)
            ),
            _ => anyhow!("could not start {label}: {error}"),
        })?;

    let mut stdin = child.stdin.take().expect("piped");
    // A large prompt fills the pipe before the agent reads it, so write it aside.
    std::thread::spawn(move || {
        let _ = stdin.write_all(input.as_bytes());
    });
    let mut errors = child.stderr.take().expect("piped");
    let (stderr_sender, stderr) = mpsc::channel();
    std::thread::spawn(move || {
        let mut text = String::new();
        let _ = errors.read_to_string(&mut text);
        let _ = stderr_sender.send(text);
    });
    let (lines, received) = mpsc::channel();
    let stdout = BufReader::new(child.stdout.take().expect("piped"));
    std::thread::spawn(move || {
        for line in stdout.lines() {
            let Ok(line) = line else { break };
            if lines.send(line).is_err() {
                break;
            }
        }
    });

    let mut child = KillOnDrop(child);
    let deadline = Instant::now() + timeout;
    let mut output = String::new();
    let mut stream = ClaudeStream::default();
    let mut codex = CodexStream::default();
    let mut last = Progress::Waiting;
    // The end of the output isn't the end of the agent, nor the other way around, so the
    // deadline and cancelling hold until both have come.
    let (mut status, mut open) = (None, true);
    let status = loop {
        if cancel.load(Ordering::Relaxed) {
            bail!("{label} was stopped.");
        }
        let Some(left) = deadline.checked_duration_since(Instant::now()) else {
            bail!("{label} timed out after {} seconds.", timeout.as_secs());
        };
        if status.is_none() {
            status = child.0.try_wait()?;
        }
        match (status, open) {
            (Some(status), false) => break status,
            (None, false) => {
                std::thread::sleep(left.min(Duration::from_millis(50)));
                continue;
            }
            _ => {}
        }
        match received.recv_timeout(left.min(Duration::from_millis(100))) {
            Ok(line) => {
                let now = match settings.agent {
                    Agent::Codex => codex.push(&line),
                    Agent::Claude => stream.push(&line),
                    Agent::Pi => None,
                };
                if let Some(now) = now
                    && now != last
                {
                    last = now;
                    progress(now);
                }
                output.push_str(&line);
                output.push('\n');
            }
            // An agent that exited but whose output another process still holds is done.
            Err(mpsc::RecvTimeoutError::Timeout) if let Some(status) = status => break status,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => open = false,
        }
    };
    let stderr = stderr
        .recv_timeout(Duration::from_millis(200))
        .unwrap_or_default();
    if !status.success() {
        let detail = one_line(if stderr.trim().is_empty() {
            &output
        } else {
            &stderr
        });
        bail!("{label} exited with {status}: {detail}");
    }
    match settings.agent {
        Agent::Codex => match std::fs::read_to_string(&answer_path) {
            Ok(answer) if !answer.trim().is_empty() => Ok(answer),
            _ => codex.answer(),
        },
        Agent::Claude => stream.answer(),
        Agent::Pi => pi_answer(&output),
    }
}

/// The agent's program, which `REXVIEW_CODEX_PATH`, `REXVIEW_CLAUDE_PATH`, or
/// `REXVIEW_PI_PATH` can replace. Codex not on `PATH` is also looked for where Codex.app
/// and ChatGPT.app keep it, as Codiff does.
fn program(agent: Agent) -> PathBuf {
    if let Some(path) = std::env::var_os(path_variable(agent)).filter(|path| !path.is_empty()) {
        return PathBuf::from(path);
    }
    let on_path = std::env::var_os("PATH").is_some_and(|paths| {
        std::env::split_paths(&paths).any(|directory| directory.join(agent.name()).is_file())
    });
    if agent == Agent::Codex && !on_path {
        let home = std::env::home_dir().unwrap_or_default();
        let bundled = [
            "Codex.app/Contents/Resources/codex",
            "ChatGPT.app/Contents/Resources/codex",
            "ChatGPT.app/Contents/Resources/codex-cli/bin/codex",
        ];
        let found = bundled.iter().find_map(|inside| {
            [Path::new("/Applications"), &home.join("Applications")]
                .iter()
                .map(|applications| applications.join(inside))
                .find(|path| path.is_file())
        });
        if let Some(path) = found {
            return path;
        }
    }
    PathBuf::from(agent.name())
}

fn path_variable(agent: Agent) -> &'static str {
    match agent {
        Agent::Codex => "REXVIEW_CODEX_PATH",
        Agent::Claude => "REXVIEW_CLAUDE_PATH",
        Agent::Pi => "REXVIEW_PI_PATH",
    }
}

/// Stops the agent when generation is cancelled or fails early.
struct KillOnDrop(Child);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        // A reaped agent has a known status, which makes these no-ops.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Reads Claude Code's `stream-json` events: what the model is doing, and the result.
#[derive(Default)]
struct ClaudeStream {
    result: Option<Value>,
}

impl ClaudeStream {
    /// Takes one line, and returns what the model is doing when the line tells.
    fn push(&mut self, line: &str) -> Option<Progress> {
        let event: Value = serde_json::from_str(line.trim()).ok()?;
        match event["type"].as_str()? {
            "result" => {
                self.result = Some(event);
                None
            }
            "stream_event" => {
                let event = &event["event"];
                let kind = match event["type"].as_str()? {
                    "content_block_start" => event["content_block"]["type"].as_str()?,
                    "content_block_delta" => event["delta"]["type"].as_str()?,
                    _ => return None,
                };
                match kind {
                    "thinking" | "thinking_delta" => Some(Progress::Thinking),
                    "text" | "tool_use" | "text_delta" | "input_json_delta" => {
                        Some(Progress::Writing)
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn answer(self) -> Result<String> {
        let result = self
            .result
            .context("Claude Code finished without a result.")?;
        let text = result["result"].as_str().unwrap_or_default();
        if result["is_error"] == Value::Bool(true) {
            let logged_out = regex::Regex::new(
                r"(?i)\b(?:not logged in|please run /login|run /login|invalid api key|authentication_error|oauth)\b",
            )
            .unwrap();
            if logged_out.is_match(text) {
                bail!(
                    "Claude Code is not logged in. Run `claude` and complete `/login`, then try again."
                );
            }
            bail!("Claude Code reported an error: {}", one_line(text));
        }
        match &result["structured_output"] {
            output @ Value::Object(_) => Ok(output.to_string()),
            _ => Ok(text.to_owned()),
        }
    }
}

/// Reads `codex exec --json` events: what the model is doing, and its last message.
#[derive(Default)]
struct CodexStream {
    message: Option<String>,
}

impl CodexStream {
    /// Takes one line, and returns what the model is doing when the line tells.
    fn push(&mut self, line: &str) -> Option<Progress> {
        let event: Value = serde_json::from_str(line.trim()).ok()?;
        let item = event["item"]["type"].as_str().unwrap_or_default();
        match (event["type"].as_str()?, item) {
            ("thread.started", _) => Some(Progress::Thinking),
            ("item.started" | "item.completed", "agent_message") => {
                if let Some(text) = event["item"]["text"].as_str()
                    && !text.trim().is_empty()
                {
                    self.message = Some(text.to_owned());
                }
                Some(Progress::Writing)
            }
            ("item.started", _) | ("item.completed", "reasoning") => Some(Progress::Thinking),
            _ => None,
        }
    }

    /// The last message, for when Codex wrote no answer file.
    fn answer(self) -> Result<String> {
        self.message.context("Codex finished without an answer.")
    }
}

/// The JSON in Pi's plain-text answer: the whole text, a fenced block, or the first
/// balanced object.
fn pi_answer(output: &str) -> Result<String> {
    let text = output.trim();
    if serde_json::from_str::<Value>(text).is_ok() {
        return Ok(text.to_owned());
    }
    let fence = regex::Regex::new(r"(?s)```(?:json)?\s*(.*?)```").unwrap();
    if let Some(block) = fence
        .captures(text)
        .map(|captures| captures[1].trim().to_owned())
        && serde_json::from_str::<Value>(&block).is_ok()
    {
        return Ok(block);
    }
    if let Some(object) = first_object(text) {
        return Ok(object.to_owned());
    }
    bail!("Pi did not answer with JSON.")
}

/// The first balanced `{...}` in `text` that parses as JSON.
fn first_object(text: &str) -> Option<&str> {
    for (start, _) in text.match_indices('{') {
        let (mut depth, mut in_string, mut escaped) = (0usize, false, false);
        for (offset, character) in text[start..].char_indices() {
            if in_string {
                match character {
                    _ if escaped => escaped = false,
                    '\\' => escaped = true,
                    '"' => in_string = false,
                    _ => {}
                }
                continue;
            }
            match character {
                '"' => in_string = true,
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        let candidate = &text[start..=start + offset];
                        if serde_json::from_str::<Value>(candidate).is_ok() {
                            return Some(candidate);
                        }
                        break;
                    }
                }
                _ => {}
            }
        }
    }
    None
}

/// `text` on one line, cut to 300 characters for a status line.
fn one_line(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(300) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_codex_events() {
        let mut stream = CodexStream::default();
        assert_eq!(
            stream.push(r#"{"type":"thread.started","thread_id":"t"}"#),
            Some(Progress::Thinking)
        );
        assert_eq!(
            stream.push(r#"{"type":"item.completed","item":{"type":"reasoning","text":"Hm"}}"#),
            Some(Progress::Thinking)
        );
        assert_eq!(
            stream.push(r#"{"type":"item.completed","item":{"type":"agent_message","text":"{\"title\":\"T\"}"}}"#),
            Some(Progress::Writing)
        );
        assert_eq!(stream.push(r#"{"type":"turn.completed","usage":{}}"#), None);
        assert_eq!(stream.answer().unwrap(), r#"{"title":"T"}"#);
        assert!(CodexStream::default().answer().is_err());
    }

    #[test]
    fn follows_claude_stream_events() {
        let mut stream = ClaudeStream::default();
        let start = |kind: &str| {
            format!(
                r#"{{"type":"stream_event","event":{{"type":"content_block_start","content_block":{{"type":"{kind}"}}}}}}"#
            )
        };
        assert_eq!(stream.push(&start("thinking")), Some(Progress::Thinking));
        assert_eq!(stream.push(&start("text")), Some(Progress::Writing));
        assert_eq!(stream.push("not json"), None);
        assert_eq!(
            stream.push(r#"{"type":"result","is_error":false,"result":"","structured_output":{"title":"T"}}"#),
            None
        );
        assert_eq!(stream.answer().unwrap(), r#"{"title":"T"}"#);

        let mut stream = ClaudeStream::default();
        stream.push(
            r#"{"type":"result","is_error":true,"result":"Not logged in · Please run /login"}"#,
        );
        assert!(
            stream
                .answer()
                .unwrap_err()
                .to_string()
                .contains("not logged in")
        );
        assert!(ClaudeStream::default().answer().is_err());
    }

    #[test]
    fn finds_json_in_pi_answers() {
        assert_eq!(pi_answer(" {\"a\":1} \n").unwrap(), "{\"a\":1}");
        assert_eq!(
            pi_answer("Here it is:\n```json\n{\"a\":\"}\"}\n```\n").unwrap(),
            "{\"a\":\"}\"}"
        );
        assert_eq!(
            pi_answer("Sure {not json} then {\"a\":{\"b\":\"\\\"}\"}} done").unwrap(),
            "{\"a\":{\"b\":\"\\\"}\"}}"
        );
        assert!(pi_answer("no json here").is_err());
    }
}
