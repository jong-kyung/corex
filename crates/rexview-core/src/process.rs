//! Programs rexview starts, such as gh or an agent, which may start others in turn.

use tokio::process::Child;

/// The process group a program started with `process_group(0)` leads, which is stopped
/// with all it holds when dropped, since dropping the program stops only the program.
pub struct Group(Option<libc::pid_t>);

impl Group {
    pub fn of(child: &Child) -> Self {
        // Never 0, which would signal rexview's own group.
        Self(
            child
                .id()
                .and_then(|id| libc::pid_t::try_from(id).ok())
                .filter(|group| *group > 0),
        )
    }

    pub fn stop(&self) {
        if let Some(group) = self.0 {
            // SAFETY: kill only sends a signal, to the group this program leads.
            unsafe { libc::kill(-group, libc::SIGKILL) };
        }
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        self.stop();
    }
}
