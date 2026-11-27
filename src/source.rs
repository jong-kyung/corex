//! Turns positional CLI arguments into a repository path and review source,
//! so the same arguments pick the same diff as Codiff.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use anyhow::{Result, bail};
use regex::Regex;

use crate::git::git_ok;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// A single commit against its first parent.
    Commit(String),
    /// `base..head`, or `base...head` when `symmetric` diffs from the merge base.
    Range {
        base: String,
        head: String,
        symmetric: bool,
    },
    /// The current branch against its merge base with `ref`, plus local changes.
    Branch(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub repo: PathBuf,
    /// `None` means local changes.
    pub source: Option<Source>,
}

static COMMIT_HASH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^[0-9a-f]{4,64}$").unwrap());
static HEAD_COMMIT_REF: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:HEAD|@)(?:(?:[~^]\d*)|\^\{[^}]+\}|@\{[^}]+\})*$").unwrap());
static REVISION_SYNTAX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:\^|~|@\{[^}]+\})").unwrap());
static RANGE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^([^.]\S*?)(\.\.\.?)([^.]\S*)$").unwrap());
static PULL_REQUEST_NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^#?[1-9]\d*$").unwrap());

pub fn parse_target(args: &[String], cwd: &Path) -> Result<Target> {
    let mut requested_path: Option<&str> = None;
    let mut source_candidate: Option<&str> = None;
    let mut range_candidate: Option<(&str, (String, String, bool))> = None;

    for (index, arg) in args.iter().enumerate() {
        if is_review_request(arg, args.get(index + 1)) {
            bail!("pull and merge requests are not supported yet");
        }
        if range_candidate.is_none()
            && source_candidate.is_none()
            && let Some(range) = parse_range(arg)
        {
            range_candidate = Some((arg, range));
            continue;
        }
        // A parsed range already fills the source slot, so the next argument is a path.
        if source_candidate.is_none() && range_candidate.is_none() && !is_explicit_path(arg) {
            source_candidate = Some(arg);
        } else if requested_path.is_none() {
            requested_path = Some(arg);
        }
    }

    let repo_for = |path: Option<&str>| cwd.join(path.unwrap_or("."));
    let mut repo = repo_for(requested_path);
    let range = match range_candidate {
        None => None,
        Some((_, (base, head, symmetric)))
            if is_commit_ref(&repo, &base) && is_commit_ref(&repo, &head) =>
        {
            Some(Source::Range {
                base,
                head,
                symmetric,
            })
        }
        // A directory can look like a range, such as `v1..v2`.
        Some((arg, _)) if requested_path.is_none() && cwd.join(arg).exists() => {
            requested_path = Some(arg);
            repo = repo_for(requested_path);
            None
        }
        // Codiff drops an unresolved range and reviews local changes, which hides the typo.
        Some((arg, _)) => bail!("could not resolve range {arg}: both ends must be commits"),
    };

    let source = match (range, source_candidate) {
        (Some(range), _) => Some(range),
        (None, None) => None,
        (None, Some(candidate)) => match resolve_source_candidate(&repo, candidate, cwd) {
            Some(source) => Some(source),
            None if requested_path.is_none() && cwd.join(candidate).exists() => {
                requested_path = Some(candidate);
                None
            }
            None if git_ok(&repo, &["rev-parse", "--show-toplevel"]) => {
                Some(Source::Branch(candidate.to_owned()))
            }
            None => {
                requested_path = requested_path.or(Some(candidate));
                None
            }
        },
    };

    Ok(Target {
        repo: repo_for(requested_path),
        source,
    })
}

fn is_review_request(arg: &str, next: Option<&String>) -> bool {
    let is_marker = ["pr", "pull-request", "mr", "merge-request"]
        .iter()
        .any(|marker| arg.eq_ignore_ascii_case(marker));
    (arg.starts_with('#') && PULL_REQUEST_NUMBER.is_match(arg))
        || arg.starts_with("https://")
        || arg.starts_with("http://")
        || (is_marker && next.is_some())
}

fn is_explicit_path(arg: &str) -> bool {
    arg.starts_with('/') || arg.starts_with("./") || arg.starts_with("../")
}

fn parse_range(arg: &str) -> Option<(String, String, bool)> {
    if is_explicit_path(arg) {
        return None;
    }
    let captures = RANGE.captures(arg)?;
    Some((
        captures[1].to_owned(),
        captures[3].to_owned(),
        &captures[2] == "...",
    ))
}

fn looks_like_commit_ref(arg: &str, cwd: &Path) -> bool {
    !cwd.join(arg).exists()
        && (COMMIT_HASH.is_match(arg)
            || HEAD_COMMIT_REF.is_match(arg)
            || REVISION_SYNTAX.is_match(arg))
}

fn is_commit_ref(repo: &Path, reference: &str) -> bool {
    git_ok(
        repo,
        &["rev-parse", "--verify", &format!("{reference}^{{commit}}")],
    )
}

fn is_branch_ref(repo: &Path, reference: &str) -> bool {
    ["refs/heads/", "refs/remotes/"].iter().any(|prefix| {
        git_ok(
            repo,
            &[
                "show-ref",
                "--verify",
                "--quiet",
                &format!("{prefix}{reference}"),
            ],
        )
    })
}

fn resolve_source_candidate(repo: &Path, candidate: &str, cwd: &Path) -> Option<Source> {
    let looks_like_commit = looks_like_commit_ref(candidate, cwd);
    if looks_like_commit && is_commit_ref(repo, candidate) {
        Some(Source::Commit(candidate.to_owned()))
    } else if is_branch_ref(repo, candidate) {
        Some(Source::Branch(candidate.to_owned()))
    } else if looks_like_commit || is_commit_ref(repo, candidate) {
        Some(Source::Commit(candidate.to_owned()))
    } else {
        None
    }
}
