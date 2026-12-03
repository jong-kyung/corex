//! The reader's own editor, `$VISUAL` or `$EDITOR`, or vi.

use std::path::Path;

use anyhow::{Result, bail};

/// Edits the file at `path` in this terminal, and returns once the editor is closed.
pub fn edit(path: &Path) -> Result<()> {
    let editor = ["VISUAL", "EDITOR"]
        .iter()
        .find_map(|name| {
            std::env::var(name)
                .ok()
                .filter(|editor| !editor.trim().is_empty())
        })
        .unwrap_or_else(|| "vi".to_owned());
    // The shell splits an editor with arguments, such as `code --wait`.
    let status = std::process::Command::new("sh")
        .arg("-c")
        .arg(format!("{editor} \"$1\""))
        .arg("sh")
        .arg(path)
        .status();
    match status {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => bail!("{editor} exited with {status}"),
        Err(error) => bail!("could not run {editor}: {error}"),
    }
}
