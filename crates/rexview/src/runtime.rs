//! The runtime the core's Git and GitHub reading runs on.

use std::future::Future;
use std::sync::LazyLock;

use tokio::runtime::Runtime;

static RUNTIME: LazyLock<Runtime> = LazyLock::new(|| {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("a runtime starts")
});

/// Runs `future` to its end on the shared runtime, from a thread outside it.
// shortcut: the review's loop and workers are threads that wait on futures; the loop becomes async next.
pub fn block_on<F: Future>(future: F) -> F::Output {
    RUNTIME.block_on(future)
}
