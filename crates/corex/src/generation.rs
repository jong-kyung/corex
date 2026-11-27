//! Writes a walkthrough with an agent on its own thread while the review is open.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread::JoinHandle;

use corex_core::prompt;
use corex_core::repo::ReviewState;
use corex_core::source::Source;
use corex_core::walkthrough::{self, Walkthrough};

use crate::agent::{self, Progress, Settings};

pub enum Update {
    Progress(Progress),
    /// The walkthrough, or why there is none.
    Done(Result<Walkthrough, String>),
}

pub struct Generation {
    /// The agent and model, such as `claude sonnet`, for the status line.
    pub label: String,
    updates: Receiver<Update>,
    cancel: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Generation {
    pub fn start(
        state: &ReviewState,
        source: Option<&Source>,
        settings: Settings,
        custom_prompt: Option<&str>,
    ) -> Self {
        let label = match &settings.model {
            Some(model) => format!("{} {model}", settings.agent.name()),
            None => settings.agent.name().to_owned(),
        };
        let request = prompt::request(state, source, custom_prompt);
        let timeout = prompt::timeout(state, settings.agent.minimum_timeout());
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
                walkthrough::normalize_with_aliases(&input, &files, &request.aliases)
            });
            let _ = sender.send(Update::Done(result.map_err(|error| format!("{error:#}"))));
        });
        Self {
            label,
            updates,
            cancel,
            thread: Some(thread),
        }
    }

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
