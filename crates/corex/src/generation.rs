//! Writes a walkthrough with an agent on its own thread while the review is open, and
//! keeps each answer in a cache so the same review opens at once next time.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread::JoinHandle;

use corex_core::prompt;
use corex_core::repo::ReviewState;
use corex_core::source::Source;
use corex_core::walkthrough::{self, Walkthrough};

use crate::agent::{self, Progress, Settings};
use crate::tui::viewed;

/// Bumped when a cached answer would no longer mean the same thing.
const CACHE_VERSION: &str = "1";

pub enum Update {
    Progress(Progress),
    /// The walkthrough, or why there is none.
    Done(Result<Walkthrough, String>),
}

/// What it takes to write a walkthrough of a review, again if asked.
pub struct Generator {
    pub source: Option<Source>,
    pub settings: Settings,
    pub custom_prompt: Option<String>,
    /// Where answers are kept, or `None` to keep none.
    pub cache: Option<PathBuf>,
}

impl Generator {
    /// The agent and model, such as `claude sonnet`, for the status line.
    pub fn label(&self) -> String {
        match &self.settings.model {
            Some(model) => format!("{} {model}", self.settings.agent.name()),
            None => self.settings.agent.name().to_owned(),
        }
    }

    /// The cached walkthrough of `state`, when an agent has written one for the same
    /// prompt and settings.
    pub fn cached(&self, state: &ReviewState) -> Option<Walkthrough> {
        let path = self.cache_path(state)?;
        let answer = std::fs::read_to_string(path).ok()?;
        let request = self.request(state, None);
        let input = parse_answer(&answer).ok()?;
        walkthrough::normalize_with_aliases(&input, &state.files, &request.aliases).ok()
    }

    /// Starts an agent on `state`. A `previous` walkthrough is handed to it to update,
    /// and the answer replaces the cached one either way.
    pub fn start(&self, state: &ReviewState, previous: Option<&Walkthrough>) -> Generation {
        let request = self.request(state, previous);
        let cache = self.cache_path(state);
        let timeout = prompt::timeout(state, self.settings.agent.minimum_timeout());
        let settings = self.settings.clone();
        let (root, files) = (state.root.clone(), state.files.clone());
        let (sender, updates) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&cancel);
        let thread = std::thread::spawn(move || {
            let progress = sender.clone();
            let result = agent::run(
                &settings,
                &root,
                &request.prompt,
                &prompt::response_schema(),
                timeout,
                &stop,
                &mut |now| {
                    let _ = progress.send(Update::Progress(now));
                },
            )
            .and_then(|answer| {
                let input = parse_answer(&answer)?;
                let walkthrough =
                    walkthrough::normalize_with_aliases(&input, &files, &request.aliases)?;
                if let Some(path) = &cache {
                    // A walkthrough that can't be cached still shows.
                    let _ = write(path, &answer);
                }
                Ok(walkthrough)
            });
            let _ = sender.send(Update::Done(result.map_err(|error| format!("{error:#}"))));
        });
        Generation {
            updates,
            cancel,
            thread: Some(thread),
        }
    }

    fn request(&self, state: &ReviewState, previous: Option<&Walkthrough>) -> prompt::Request {
        let custom = self.custom_prompt.as_deref();
        prompt::request(state, self.source.as_ref(), custom, previous)
    }

    /// Names the answer by everything that shapes it. The previous walkthrough is left
    /// out, so regenerating replaces the answer for the review rather than adding one.
    fn cache_path(&self, state: &ReviewState) -> Option<PathBuf> {
        let key = viewed::hash(&[
            CACHE_VERSION.to_owned(),
            self.settings.agent.name().to_owned(),
            self.settings.model.clone().unwrap_or_default(),
            self.settings.effort.clone().unwrap_or_default(),
            prompt::response_schema().to_string(),
            self.request(state, None).prompt,
        ]);
        Some(self.cache.as_ref()?.join(format!("{key}.json")))
    }
}

/// `$XDG_CACHE_HOME/corex/walkthroughs`, or `~/.cache/corex/walkthroughs`.
pub fn default_cache() -> Option<PathBuf> {
    let xdg = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute());
    let home = std::env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .map(|home| Path::new(&home).join(".cache"));
    Some(xdg.or(home)?.join("corex").join("walkthroughs"))
}

fn write(path: &Path, answer: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension("json.tmp");
    std::fs::write(&temporary, answer)?;
    std::fs::rename(temporary, path)
}

pub struct Generation {
    updates: Receiver<Update>,
    cancel: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Generation {
    /// The next update, if one has come in.
    pub fn poll(&self) -> Option<Update> {
        self.updates.try_recv().ok()
    }
}

impl Drop for Generation {
    /// Stops the agent rather than leave it running after corex quits.
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The answer as JSON, or the first object in it when the agent added words around it.
fn parse_answer(answer: &str) -> anyhow::Result<serde_json::Value> {
    if let Ok(value) = serde_json::from_str(answer) {
        return Ok(value);
    }
    let start = answer.find('{');
    let end = answer.rfind('}');
    match (start, end) {
        (Some(start), Some(end)) if start < end => Ok(serde_json::from_str(&answer[start..=end])?),
        _ => anyhow::bail!("The agent did not return JSON."),
    }
}
