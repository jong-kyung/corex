//! Saves viewed marks of a pull request's files to GitHub on its own thread, one at a
//! time in the order the reviewer made them.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;

use corex_core::repo::pull_request::{PullRequest, set_viewed};

struct Job {
    root: PathBuf,
    pull_request: PullRequest,
    path: String,
    viewed: bool,
}

/// A saved mark, or why it wasn't saved.
pub struct Saved {
    pub path: String,
    pub viewed: bool,
    pub result: Result<(), String>,
}

pub struct ViewedSync {
    jobs: Option<Sender<Job>>,
    saved: Receiver<Saved>,
    thread: Option<JoinHandle<()>>,
    /// Marks sent for each file and not yet saved.
    pending: HashMap<String, usize>,
}

impl ViewedSync {
    pub fn start() -> Self {
        let (jobs, queue) = mpsc::channel::<Job>();
        let (results, saved) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            for job in queue {
                let result = set_viewed(&job.root, &job.pull_request, &job.path, job.viewed)
                    .map_err(|error| format!("{error:#}"));
                let saved = Saved {
                    path: job.path,
                    viewed: job.viewed,
                    result,
                };
                if results.send(saved).is_err() {
                    break;
                }
            }
        });
        Self {
            jobs: Some(jobs),
            saved,
            thread: Some(thread),
            pending: HashMap::new(),
        }
    }

    pub fn send(&mut self, root: PathBuf, pull_request: PullRequest, path: String, viewed: bool) {
        *self.pending.entry(path.clone()).or_default() += 1;
        if let Some(jobs) = &self.jobs {
            let _ = jobs.send(Job {
                root,
                pull_request,
                path,
                viewed,
            });
        }
    }

    /// The next saved mark, and whether another mark of the same file is still on its
    /// way, which would make undoing a failure wrong.
    pub fn poll(&mut self) -> Option<(Saved, bool)> {
        let saved = self.saved.try_recv().ok()?;
        let left = self.pending.entry(saved.path.clone()).or_default();
        *left = left.saturating_sub(1);
        let more = *left > 0;
        Some((saved, more))
    }

    pub fn busy(&self) -> bool {
        self.pending.values().any(|count| *count > 0)
    }
}

impl Drop for ViewedSync {
    /// Saves the marks still waiting before corex quits, so none is lost.
    fn drop(&mut self) {
        self.jobs = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
