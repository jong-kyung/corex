//! Asks for a line of text in Rex's command palette with `rex.ui.input`, which takes
//! text through the system's input method, on its own thread so the review keeps going.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};

use serde_json::{Value, json};

/// A prompt runs only inside an action, so the script defines one for `rex do` to run.
const SCRIPT: &str = r#"rex.action{
  name = "corex_input",
  title = "corex: input",
  args = { title = "string", value = "string?" },
  run = function(ctx, args)
    local text, why = rex.ui.input{ title = args.title, value = args.value }
    if text == nil then return { reason = why } end
    return { text = text }
  end,
}
"#;

/// Whether corex runs in a Rex terminal, where the palette can ask.
pub fn available() -> bool {
    std::env::var_os("REX_BLOCK").is_some_and(|block| !block.is_empty())
}

/// What the palette brought back.
pub enum Answer {
    Text(String),
    Cancelled,
    /// Rex couldn't ask, such as when no app can show the palette, so corex asks itself.
    Unavailable(String),
}

pub struct Asking {
    answer: Receiver<Answer>,
}

impl Asking {
    pub fn start(title: &str, value: &str) -> Self {
        let (sender, answer) = mpsc::channel();
        let args = json!({ "title": title, "value": value }).to_string();
        std::thread::spawn(move || {
            let _ = sender.send(ask(&args));
        });
        Self { answer }
    }

    pub fn poll(&self) -> Option<Answer> {
        self.answer.try_recv().ok()
    }
}

fn ask(args: &str) -> Answer {
    let script = std::env::temp_dir().join(format!("corex-input-{}.lua", std::process::id()));
    if let Err(error) = std::fs::write(&script, SCRIPT) {
        return Answer::Unavailable(error.to_string());
    }
    let output = Command::new(program())
        .arg("do")
        .arg(&script)
        .args(["--action", "corex_input", "--args", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .and_then(|mut child| {
            if let Some(mut stdin) = child.stdin.take() {
                stdin.write_all(args.as_bytes())?;
            }
            child.wait_with_output()
        });
    let _ = std::fs::remove_file(&script);
    let output = match output {
        Ok(output) if output.status.success() => output,
        Ok(output) => {
            return Answer::Unavailable(String::from_utf8_lossy(&output.stderr).trim().to_owned());
        }
        Err(error) => return Answer::Unavailable(error.to_string()),
    };
    let result: Value = serde_json::from_slice(&output.stdout).unwrap_or_default();
    match (result["text"].as_str(), result["reason"].as_str()) {
        (Some(text), _) => Answer::Text(text.to_owned()),
        (None, Some("cancelled")) => Answer::Cancelled,
        (None, reason) => Answer::Unavailable(reason.unwrap_or("no answer").to_owned()),
    }
}

/// `rex`, from `COREX_REX_PATH`, the directory Rex names, or `PATH`.
fn program() -> PathBuf {
    if let Some(path) = std::env::var_os("COREX_REX_PATH").filter(|path| !path.is_empty()) {
        return PathBuf::from(path);
    }
    std::env::var_os("REX_BIN_DIR")
        .map(|dir| PathBuf::from(dir).join("rex"))
        .filter(|path| path.is_file())
        .unwrap_or_else(|| PathBuf::from("rex"))
}
