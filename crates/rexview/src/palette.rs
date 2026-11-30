//! Asks for a line of text in Rex's command palette with `rex.ui.input`, which takes
//! text through the system's input method, on its own thread so the review keeps going.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};

use serde_json::{Value, json};
use tokio::sync::Notify;

/// A prompt runs only inside an action, so the script defines them for `rex do` to run:
/// one for text, and one for a choice from a list given as JSON.
const SCRIPT: &str = r#"rex.action{
  name = "rexview_input",
  title = "rexview: input",
  args = { title = "string", value = "string?" },
  run = function(ctx, args)
    local text, why = rex.ui.input{ title = args.title, value = args.value }
    if text == nil then return { reason = why } end
    return { text = text }
  end,
}
rex.action{
  name = "rexview_pick",
  title = "rexview: pick",
  args = { title = "string", items = "string" },
  run = function(ctx, args)
    local id, why = rex.ui.pick{ title = args.title, items = rex.json.decode(args.items) }
    if id == nil then return { reason = why } end
    return { text = id }
  end,
}
"#;

/// Whether rexview runs in a Rex terminal, where the palette can ask.
pub fn available() -> bool {
    std::env::var_os("REX_BLOCK").is_some_and(|block| !block.is_empty())
}

/// What the palette brought back.
pub enum Answer {
    Text(String),
    Cancelled,
    /// Rex couldn't ask, such as when no app can show the palette, so rexview asks itself.
    Unavailable(String),
}

pub struct Asking {
    answer: Receiver<Answer>,
}

impl Asking {
    /// Asks for text, waking `wake` once it is in.
    pub fn start(title: &str, value: &str, wake: Arc<Notify>) -> Self {
        Self::run(
            "rexview_input",
            json!({ "title": title, "value": value }),
            wake,
        )
    }

    /// Asks to choose one of `items`, as ids and titles. The answer's text is the id.
    pub fn pick(title: &str, items: &[(String, String)], wake: Arc<Notify>) -> Self {
        let items: Vec<Value> = items
            .iter()
            .map(|(id, title)| json!({ "id": id, "title": title }))
            .collect();
        let items = Value::Array(items).to_string();
        Self::run(
            "rexview_pick",
            json!({ "title": title, "items": items }),
            wake,
        )
    }

    fn run(action: &'static str, args: Value, wake: Arc<Notify>) -> Self {
        let (sender, answer) = mpsc::channel();
        let args = args.to_string();
        // A thread, since the palette waits on the reviewer for as long as they take.
        std::thread::spawn(move || {
            let _ = sender.send(ask(action, &args));
            wake.notify_one();
        });
        Self { answer }
    }

    pub fn poll(&self) -> Option<Answer> {
        self.answer.try_recv().ok()
    }
}

/// The script in a file under a name nobody can guess or have made first, removed when
/// dropped.
fn script() -> std::io::Result<tempfile::NamedTempFile> {
    let mut file = tempfile::Builder::new()
        .prefix("rexview-input-")
        .suffix(".lua")
        .tempfile()?;
    file.write_all(SCRIPT.as_bytes())?;
    file.flush()?;
    Ok(file)
}

fn ask(action: &str, args: &str) -> Answer {
    let script = match script() {
        Ok(script) => script,
        Err(error) => return Answer::Unavailable(error.to_string()),
    };
    let output = Command::new(program())
        .arg("do")
        .arg(script.path())
        .args(["--action", action, "--args", "-"])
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_script_file_follows_no_link_made_first() {
        // A link where a guessable name would have put the script.
        let victim = tempfile::NamedTempFile::new().unwrap();
        let guess = std::env::temp_dir().join(format!("rexview-input-{}.lua", std::process::id()));
        let _ = std::fs::remove_file(&guess);
        std::os::unix::fs::symlink(victim.path(), &guess).unwrap();
        let file = script().unwrap();
        assert_ne!(file.path(), guess);
        assert_eq!(std::fs::read_to_string(file.path()).unwrap(), SCRIPT);
        assert_eq!(std::fs::read_to_string(victim.path()).unwrap(), "");
        std::fs::remove_file(guess).unwrap();
    }
}
