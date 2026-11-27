use std::ffi::OsStr;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};

/// Runs `git -C repo args` and returns stdout decoded as lossy UTF-8.
pub fn git<S: AsRef<OsStr>>(repo: &Path, args: &[S]) -> Result<String> {
    Ok(String::from_utf8_lossy(&git_bytes(repo, args, None)?).into_owned())
}

/// Runs `git -C repo args`, optionally feeding `input` to stdin, and returns raw stdout.
pub fn git_bytes<S: AsRef<OsStr>>(
    repo: &Path,
    args: &[S],
    input: Option<&[u8]>,
) -> Result<Vec<u8>> {
    let mut child = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("failed to start git")?;

    // Write stdin on another thread so a large stdout can't deadlock the pipe.
    let writer = input.map(|input| {
        let mut stdin = child.stdin.take().expect("stdin is piped");
        let input = input.to_vec();
        std::thread::spawn(move || stdin.write_all(&input))
    });
    let output = child.wait_with_output().context("failed to wait for git")?;
    if let Some(writer) = writer {
        let _ = writer.join();
    }

    if !output.status.success() {
        let command = args
            .iter()
            .map(|arg| arg.as_ref().to_string_lossy())
            .collect::<Vec<_>>();
        bail!(
            "git {} failed: {}",
            command.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(output.stdout)
}

/// Returns whether `git -C repo args` exits successfully.
pub fn git_ok<S: AsRef<OsStr>>(repo: &Path, args: &[S]) -> bool {
    Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}
