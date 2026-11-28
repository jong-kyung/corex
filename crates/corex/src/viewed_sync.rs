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
    ledger: Ledger,
}

/// For each file, the marks sent and not yet answered, and the mark GitHub last
/// confirmed, which a failure goes back to.
#[derive(Default)]
struct Ledger {
    pending: HashMap<String, usize>,
    confirmed: HashMap<String, bool>,
}

impl Ledger {
    fn sent(&mut self, path: &str, viewed: bool) {
        let pending = self.pending.entry(path.to_owned()).or_default();
        // With nothing on its way, GitHub has what the file showed before this mark.
        if *pending == 0 {
            self.confirmed.insert(path.to_owned(), !viewed);
        }
        *pending += 1;
    }

    /// Takes GitHub's answer to a mark, and returns the mark the file should go back to
    /// once the last one sent has failed.
    fn answered(&mut self, path: &str, viewed: bool, saved: bool) -> Option<bool> {
        let pending = self.pending.entry(path.to_owned()).or_default();
        *pending = pending.saturating_sub(1);
        if saved {
            self.confirmed.insert(path.to_owned(), viewed);
            return None;
        }
        (*pending == 0).then(|| self.confirmed.get(path).copied().unwrap_or(!viewed))
    }

    fn busy(&self) -> bool {
        self.pending.values().any(|count| *count > 0)
    }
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
            ledger: Ledger::default(),
        }
    }

    pub fn send(&mut self, root: PathBuf, pull_request: PullRequest, path: String, viewed: bool) {
        self.ledger.sent(&path, viewed);
        if let Some(jobs) = &self.jobs {
            let _ = jobs.send(Job {
                root,
                pull_request,
                path,
                viewed,
            });
        }
    }

    /// The next answer from GitHub, with the mark to restore when the last mark of its
    /// file failed. A failure with a later mark on its way leaves the file alone.
    pub fn poll(&mut self) -> Option<(Saved, Option<bool>)> {
        let saved = self.saved.try_recv().ok()?;
        let restore = self
            .ledger
            .answered(&saved.path, saved.viewed, saved.result.is_ok());
        Some((saved, restore))
    }

    pub fn busy(&self) -> bool {
        self.ledger.busy()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_goes_back_to_what_github_last_confirmed() {
        // Two marks that both fail leave the file as it was.
        let mut ledger = Ledger::default();
        ledger.sent("a.rs", true);
        ledger.sent("a.rs", false);
        assert_eq!(
            ledger.answered("a.rs", true, false),
            None,
            "the second mark decides"
        );
        assert_eq!(ledger.answered("a.rs", false, false), Some(false));
        assert!(!ledger.busy());

        // A saved mark followed by a failed one goes back to the saved one.
        ledger.sent("a.rs", true);
        ledger.sent("a.rs", false);
        assert_eq!(ledger.answered("a.rs", true, true), None);
        assert_eq!(ledger.answered("a.rs", false, false), Some(true));
    }
}
