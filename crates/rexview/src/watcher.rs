//! Polls the working tree on its own thread and says once when it has changed.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use rexview_core::watch::signature;

/// How often the working tree is checked, as often as Codiff checks a focused window.
const INTERVAL: Duration = Duration::from_millis(2_500);

pub struct Watcher {
    changed: Receiver<()>,
    stop: Arc<AtomicBool>,
}

impl Watcher {
    /// Takes the working tree under `root` as it is now, and watches for changes to it.
    pub fn start(root: PathBuf) -> Self {
        let (sender, changed) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        // Taken before returning, so a change made right after can't become the baseline.
        let baseline = crate::runtime::block_on(signature(&root)).ok();
        std::thread::spawn(move || {
            loop {
                for _ in 0..25 {
                    std::thread::sleep(INTERVAL / 25);
                    if stopped.load(Ordering::Relaxed) {
                        return;
                    }
                }
                // A failed check, such as Git busy rewriting the index, waits for the next.
                let Ok(now) = crate::runtime::block_on(signature(&root)) else {
                    continue;
                };
                if baseline != Some(now) {
                    let _ = sender.send(());
                    return;
                }
            }
        });
        Self { changed, stop }
    }

    /// Whether the working tree has changed since the watcher started.
    pub fn changed(&self) -> bool {
        self.changed.try_recv().is_ok()
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}
