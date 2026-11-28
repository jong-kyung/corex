//! GitHub pull requests, read with `gh api` as Codiff reads them, so their sections and
//! hunk ids match Codiff's.

use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::LazyLock;

use anyhow::{Context, Result, anyhow, bail};
use regex::Regex;
use serde_json::Value;

use super::{ChangedFile, FileStatus, LoadState, Section, SectionKind, file_sort};
use crate::git::git;
use crate::source::{PullRequestRef, github_repository};

/// Git and GitHub mark a binary file with this line in its patch.
static BINARY_PATCH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^Binary files .* differ").unwrap());

/// What corex shows about a pull request besides its files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullRequest {
    pub reference: PullRequestRef,
    pub title: String,
    /// The author's description, which a walkthrough takes as intent, not proof.
    pub description: Option<String>,
    pub head_sha: String,
    pub author: Option<String>,
}

/// Reads the pull request's files and details. The repository must have a remote for
/// the pull request's repository, as Codiff requires.
pub fn read(root: &Path, reference: &PullRequestRef) -> Result<(Vec<ChangedFile>, PullRequest)> {
    let base = format!(
        "repos/{}/{}/pulls/{}",
        reference.owner, reference.repo, reference.number
    );
    let metadata: Value = serde_json::from_slice(&gh(
        root,
        &["-H", "Accept: application/vnd.github.full+json", &base],
    )?)
    .context("gh returned pull request details that aren't JSON")?;
    let pages: Value = serde_json::from_slice(&gh(
        root,
        &[
            "--paginate",
            "--slurp",
            &format!("{base}/files?per_page=100"),
        ],
    )?)
    .context("gh returned pull request files that aren't JSON")?;
    let diff = gh(
        root,
        &["-H", "Accept: application/vnd.github.v3.diff", &base],
    )?;
    let diff = String::from_utf8_lossy(&diff);

    let head_sha = metadata["head"]["sha"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    check_remote(root, reference, &head_sha)?;
    let patches = split_diff(&diff);
    let mut files: Vec<ChangedFile> = pages
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|page| page.as_array().into_iter().flatten())
        .filter_map(|file| changed_file(reference, file, &patches))
        .collect();
    files.sort_by(|left, right| file_sort(&left.path, &right.path));

    let description = metadata["body"]
        .as_str()
        .map(|body| {
            body.trim_start_matches(['\r', '\n', ' ', '\t'])
                .trim_end()
                .to_owned()
        })
        .filter(|body| !body.is_empty());
    let pull_request = PullRequest {
        reference: reference.clone(),
        title: metadata["title"].as_str().unwrap_or_default().to_owned(),
        description,
        head_sha,
        author: metadata["user"]["login"].as_str().map(str::to_owned),
    };
    Ok((files, pull_request))
}

fn changed_file(
    reference: &PullRequestRef,
    file: &Value,
    patches: &[(Option<String>, String)],
) -> Option<ChangedFile> {
    let path = file["filename"].as_str()?.to_owned();
    let old_path = file["previous_filename"].as_str().map(str::to_owned);
    let status = match file["status"].as_str().unwrap_or_default() {
        "added" => FileStatus::Added,
        "removed" => FileStatus::Deleted,
        "renamed" => FileStatus::Renamed,
        _ => FileStatus::Modified,
    };
    // The whole diff's chunk for the file, or else the files list's own patch. A type
    // change, such as a file becoming a symlink, has two chunks for one path, and the
    // last is kept, as Codiff keeps it: keeping both would add a hunk, which would
    // shift the hunk ids that walkthroughs written in Codiff refer to.
    let named = patches
        .iter()
        .rev()
        .find(|(chunk_path, _)| chunk_path.as_deref() == Some(path.as_str()));
    // A chunk without hunks, for a binary or a mode change, names its file only in its
    // header, and a rename to a quoted name names it quoted. Codiff misses such a chunk
    // and shows a binary file, but either way the section has one synthetic hunk, so
    // finding it changes no hunk id. The header names both paths, so it can't match
    // another file.
    let old = format!("a/{}", old_path.as_deref().unwrap_or(&path));
    let new = format!("b/{path}");
    // Git quotes a path with unusual characters, and non-ASCII ones unless told not to.
    let headers = [true, false].map(|non_ascii| {
        format!(
            "diff --git {} {}",
            quote_path(&old, non_ascii),
            quote_path(&new, non_ascii)
        )
    });
    let by_header = || {
        patches.iter().rev().find(|(_, chunk)| {
            chunk
                .lines()
                .next()
                .is_some_and(|line| headers.iter().any(|header| header == line))
        })
    };
    let patch = named
        .or_else(by_header)
        .map(|(_, chunk)| chunk.clone())
        .unwrap_or_else(|| patch_from_file(file, &path, old_path.as_deref().unwrap_or(&path)));
    let binary = patch.is_empty() || BINARY_PATCH.is_match(&patch);
    let section = Section {
        id: format!("{path}:pull-request:{}", reference.number),
        kind: SectionKind::PullRequest,
        load_state: if binary {
            LoadState::Binary
        } else {
            LoadState::Ready
        },
        summary: binary.then(|| "Binary file changed.".to_owned()),
        // A binary patch names the blobs, which tell one version from another.
        identity: binary.then(|| patch.clone()),
        patch: if binary { String::new() } else { patch },
        binary,
    };
    Some(ChangedFile {
        path,
        old_path,
        status,
        generated: false,
        sections: vec![section],
    })
}

/// Splits a whole pull request diff into each file's chunk, named by the file's new
/// path, or its old one when it was deleted. A chunk that names neither, as a binary
/// one doesn't, has no name.
fn split_diff(diff: &str) -> Vec<(Option<String>, String)> {
    let mut chunks = Vec::new();
    let starts: Vec<usize> = diff
        .match_indices("diff --git ")
        .map(|(at, _)| at)
        .filter(|&at| at == 0 || diff.as_bytes()[at - 1] == b'\n')
        .collect();
    for (index, &start) in starts.iter().enumerate() {
        let end = starts.get(index + 1).copied().unwrap_or(diff.len());
        // Only the line breaks between chunks go, since spaces at the end are content.
        let chunk = diff[start..end].trim_end_matches('\n');
        let line = |prefix: &str| {
            chunk
                .lines()
                .find_map(|line| line.strip_prefix(prefix))
                .map(str::to_owned)
        };
        let new_path = line("+++ b/");
        let old_path = line("--- a/");
        let path = new_path
            .filter(|path| path != "/dev/null")
            .or_else(|| line("rename to "))
            .or(old_path);
        chunks.push((path, format!("{chunk}\n")));
    }
    chunks
}

/// `path` as Git writes it in a diff header: in double quotes with C escapes when it
/// holds a quote, a backslash, a control character, or, when `non_ascii` is set, as
/// Git's core.quotePath has it by default, any byte outside ASCII.
fn quote_path(path: &str, non_ascii: bool) -> String {
    let needs_quotes = |byte: u8| {
        byte == b'"' || byte == b'\\' || byte < 0x20 || byte == 0x7f || (non_ascii && byte >= 0x80)
    };
    if !path.bytes().any(needs_quotes) {
        return path.to_owned();
    }
    let mut quoted = String::from("\"");
    for character in path.chars() {
        let mut buffer = [0; 4];
        let bytes = character.encode_utf8(&mut buffer).as_bytes();
        if !bytes.iter().copied().any(needs_quotes) {
            quoted.push(character);
            continue;
        }
        for &byte in bytes {
            match byte {
                b'"' => quoted.push_str("\\\""),
                b'\\' => quoted.push_str("\\\\"),
                0x07 => quoted.push_str("\\a"),
                0x08 => quoted.push_str("\\b"),
                b'\t' => quoted.push_str("\\t"),
                b'\n' => quoted.push_str("\\n"),
                0x0b => quoted.push_str("\\v"),
                0x0c => quoted.push_str("\\f"),
                b'\r' => quoted.push_str("\\r"),
                _ => quoted.push_str(&format!("\\{byte:03o}")),
            }
        }
    }
    quoted.push('"');
    quoted
}

/// Builds a patch from the files list's hunks when the whole diff lacks the file.
fn patch_from_file(file: &Value, path: &str, old_path: &str) -> String {
    let Some(hunks) = file["patch"].as_str().filter(|hunks| !hunks.is_empty()) else {
        return String::new();
    };
    let quote = |path: &str| path.replace('\\', "\\\\").replace('\n', "\\n");
    let status = file["status"].as_str().unwrap_or_default();
    let old = match status {
        "added" => "--- /dev/null".to_owned(),
        _ => format!("--- a/{}", quote(old_path)),
    };
    let new = match status {
        "removed" => "+++ /dev/null".to_owned(),
        _ => format!("+++ b/{}", quote(path)),
    };
    format!(
        "diff --git a/{} b/{}\n{old}\n{new}\n{hunks}\n",
        quote(old_path),
        quote(path)
    )
}

/// Fails unless a remote of the repository is the pull request's repository: a
/// github.com remote with its name, or another remote with its name whose pull request
/// head is the one GitHub reports, such as an SSH host alias.
fn check_remote(root: &Path, reference: &PullRequestRef, head_sha: &str) -> Result<()> {
    let names = git(root, &["remote"]).unwrap_or_default();
    // The configured URLs, not `git remote -v`, which applies insteadOf rewrites. Push
    // URLs count too, since a number resolves through them.
    let mut remotes: Vec<(String, String)> = names
        .lines()
        .filter(|name| !name.trim().is_empty())
        .flat_map(|name| {
            ["url", "pushurl"].into_iter().flat_map(move |key| {
                let urls = git(
                    root,
                    &["config", "--get-all", &format!("remote.{name}.{key}")],
                );
                urls.unwrap_or_default()
                    .lines()
                    .map(|url| (name.to_owned(), url.trim().to_owned()))
                    .filter(|(_, url)| !url.is_empty())
                    .collect::<Vec<_>>()
            })
        })
        .collect();
    remotes.sort_by_key(|(name, _)| name != "origin");
    let same = |owner: &str, repo: &str| {
        owner.eq_ignore_ascii_case(&reference.owner) && repo.eq_ignore_ascii_case(&reference.repo)
    };
    if remotes
        .iter()
        .any(|(_, url)| github_repository(url).is_some_and(|(owner, repo)| same(&owner, &repo)))
    {
        return Ok(());
    }
    let head_ref = format!("refs/pull/{}/head", reference.number);
    for (name, url) in &remotes {
        let Some((owner, repo)) = repository_path(url) else {
            continue;
        };
        if !same(&owner, &repo) || head_sha.is_empty() {
            continue;
        }
        let listed = git(root, &["ls-remote", "--refs", name, &head_ref]).unwrap_or_default();
        if listed.lines().any(|line| {
            let mut fields = line.split_whitespace();
            fields
                .next()
                .is_some_and(|sha| sha.eq_ignore_ascii_case(head_sha))
                && fields.next() == Some(head_ref.as_str())
        }) {
            return Ok(());
        }
    }
    bail!(
        "Pull request {}/{} does not match a GitHub remote in this repository.",
        reference.owner,
        reference.repo
    )
}

/// The last two path segments of any remote URL, whatever its host.
fn repository_path(url: &str) -> Option<(String, String)> {
    let path = match url.split_once("://") {
        Some((_, rest)) => &rest[rest.find('/')?..],
        None => url.split_once(':')?.1,
    };
    let path = path.trim_matches('/').trim_end_matches(".git");
    let (owner, repo) = path.split_once('/')?;
    (!repo.contains('/')).then(|| (owner.to_owned(), repo.to_owned()))
}

/// Runs `gh api` in `root` against github.com, which every pull request corex reads
/// is on, even when GH_HOST names a GitHub Enterprise server. `COREX_GH_PATH` can name
/// another program.
fn gh(root: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let program = std::env::var("COREX_GH_PATH")
        .ok()
        .filter(|path| !path.trim().is_empty())
        .unwrap_or_else(|| "gh".to_owned());
    let output = Command::new(program)
        .args(["api", "--hostname", "github.com"])
        .args(args)
        .current_dir(root)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| match error.kind() {
            std::io::ErrorKind::NotFound => anyhow!(
                "GitHub support requires gh. Install gh, authenticate it, and check that `gh --version` works, or set COREX_GH_PATH to its path."
            ),
            _ => anyhow!("could not run gh: {error}"),
        })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("gh api {}: {}", args.last().unwrap_or(&""), stderr.trim());
    }
    Ok(output.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_a_pull_request_diff_by_file() {
        let diff = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n-a\n+b\n\
            diff --git a/gone.rs b/gone.rs\ndeleted file mode 100644\n--- a/gone.rs\n+++ /dev/null\n@@ -1 +0,0 @@\n-x\n\
            diff --git a/old.rs b/new.rs\nsimilarity index 100%\nrename from old.rs\nrename to new.rs\n";
        let chunks = split_diff(diff);
        let paths: Vec<Option<&str>> = chunks.iter().map(|(path, _)| path.as_deref()).collect();
        assert_eq!(paths, [Some("a.rs"), Some("gone.rs"), Some("new.rs")]);
        assert_eq!(
            chunks[0].1,
            "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n-a\n+b\n"
        );
    }

    #[test]
    fn sections_are_named_like_codiff() {
        let reference = PullRequestRef {
            owner: "o".into(),
            repo: "r".into(),
            number: 7,
        };
        let file = serde_json::json!({ "filename": "a.rs", "status": "modified", "patch": "@@ -1 +1 @@\n-a\n+b" });
        let changed = changed_file(&reference, &file, &[]).unwrap();
        assert_eq!(changed.sections[0].id, "a.rs:pull-request:7");
        assert_eq!(
            changed.sections[0].patch,
            "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n-a\n+b\n"
        );

        let binary = serde_json::json!({ "filename": "logo.png", "status": "added" });
        let patches = [(Some("logo.png".to_owned()), "diff --git a/logo.png b/logo.png\nindex 0000000..1234567\nBinary files /dev/null and b/logo.png differ\n".to_owned())];
        let changed = changed_file(&reference, &binary, &patches).unwrap();
        assert!(changed.sections[0].binary && changed.sections[0].identity.is_some());
    }

    #[test]
    fn a_binary_change_keeps_its_blobs() {
        let reference = PullRequestRef {
            owner: "o".into(),
            repo: "r".into(),
            number: 7,
        };
        // A binary change has no +++ or --- lines, and the files list has no patch for it.
        let diff = "diff --git a/logo.png b/logo.png\nindex 1111111..2222222 100644\nBinary files a/logo.png and b/logo.png differ\n";
        let file = serde_json::json!({ "filename": "logo.png", "status": "modified" });
        let section = &changed_file(&reference, &file, &split_diff(diff))
            .unwrap()
            .sections[0];
        assert!(section.binary);
        assert!(
            section
                .identity
                .as_deref()
                .is_some_and(|identity| identity.contains("1111111..2222222")),
            "{section:?}"
        );
    }

    #[test]
    fn a_mode_change_is_not_binary_and_keeps_codiffs_hunk_id() {
        let reference = PullRequestRef {
            owner: "o".into(),
            repo: "r".into(),
            number: 7,
        };
        let diff = "diff --git a/run.sh b/run.sh\nold mode 100644\nnew mode 100755\n";
        let file = serde_json::json!({ "filename": "run.sh", "status": "modified" });
        let changed = changed_file(&reference, &file, &split_diff(diff)).unwrap();
        let section = &changed.sections[0];
        assert!(
            !section.binary && section.patch.contains("new mode 100755"),
            "{section:?}"
        );
        let hunks = crate::hunks::section_hunks(&changed, section);
        let ids: Vec<&str> = hunks.iter().map(|hunk| hunk.id.as_str()).collect();
        assert_eq!(
            ids,
            ["run.sh:pull-request:7:h1"],
            "one synthetic hunk, as Codiff has"
        );
    }

    #[test]
    fn headers_with_quoted_paths_still_match() {
        let reference = PullRequestRef {
            owner: "o".into(),
            repo: "r".into(),
            number: 7,
        };
        for (name, header) in [
            (
                "quote\"run.sh",
                r#"diff --git "a/quote\"run.sh" "b/quote\"run.sh""#,
            ),
            (
                "한글.sh",
                r#"diff --git "a/\355\225\234\352\270\200.sh" "b/\355\225\234\352\270\200.sh""#,
            ),
            ("한글.sh", "diff --git a/한글.sh b/한글.sh"),
            (
                "tab\there.sh",
                r#"diff --git "a/tab\there.sh" "b/tab\there.sh""#,
            ),
        ] {
            let diff = format!("{header}\nold mode 100644\nnew mode 100755\n");
            let file = serde_json::json!({ "filename": name, "status": "modified" });
            let section = &changed_file(&reference, &file, &split_diff(&diff))
                .unwrap()
                .sections[0];
            assert!(!section.binary, "{header}");
        }
    }

    #[test]
    fn a_rename_to_a_quoted_name_still_matches() {
        let reference = PullRequestRef {
            owner: "o".into(),
            repo: "r".into(),
            number: 7,
        };
        let diff = "diff --git a/old b/\"quote\\\"new\"\nsimilarity index 100%\nrename from old\nrename to \"quote\\\"new\"\n";
        let diff = diff.replace("b/\"quote", "\"b/quote");
        let file = serde_json::json!({ "filename": "quote\"new", "previous_filename": "old", "status": "renamed" });
        let section = &changed_file(&reference, &file, &split_diff(&diff))
            .unwrap()
            .sections[0];
        assert!(!section.binary, "{diff}");
    }

    #[test]
    fn chunks_keep_trailing_whitespace() {
        let diff = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,2 +1,2 @@\n-before\n+after   \n \n";
        assert!(
            split_diff(diff)[0].1.ends_with("+after   \n \n"),
            "{:?}",
            split_diff(diff)[0].1
        );
    }

    #[test]
    fn a_type_change_keeps_its_last_block_as_codiff_does() {
        let reference = PullRequestRef {
            owner: "o".into(),
            repo: "r".into(),
            number: 7,
        };
        let diff = "diff --git a/link b/link\ndeleted file mode 100644\n--- a/link\n+++ /dev/null\n@@ -1 +0,0 @@\n-text\n\
            diff --git a/link b/link\nnew file mode 120000\n--- /dev/null\n+++ b/link\n@@ -0,0 +1 @@\n+target\n";
        let file = serde_json::json!({ "filename": "link", "status": "modified" });
        let patch = &changed_file(&reference, &file, &split_diff(diff))
            .unwrap()
            .sections[0]
            .patch;
        assert!(
            patch.contains("new file mode 120000") && !patch.contains("deleted file mode"),
            "{patch}"
        );
    }

    #[test]
    fn a_push_url_counts_as_a_remote() {
        let directory = tempfile::TempDir::new().unwrap();
        let root = directory.path();
        let git = |args: &[&str]| {
            assert!(
                Command::new("git")
                    .arg("-C")
                    .arg(root)
                    .args(args)
                    .status()
                    .unwrap()
                    .success()
            )
        };
        git(&["init", "-q"]);
        git(&[
            "remote",
            "add",
            "origin",
            "https://gitlab.com/company/mirror.git",
        ]);
        git(&[
            "remote",
            "set-url",
            "--push",
            "origin",
            "https://github.com/owner/project.git",
        ]);
        let reference = PullRequestRef {
            owner: "owner".into(),
            repo: "project".into(),
            number: 3,
        };
        check_remote(root, &reference, "").unwrap();
        let other = PullRequestRef {
            owner: "someone".into(),
            ..reference
        };
        assert!(check_remote(root, &other, "").is_err());
    }

    #[test]
    fn reads_remote_paths() {
        assert_eq!(
            repository_path("git@github-work:Owner/Repo.git"),
            Some(("Owner".into(), "Repo".into()))
        );
        assert_eq!(
            repository_path("ssh://git@host:22/o/r"),
            Some(("o".into(), "r".into()))
        );
        assert_eq!(
            github_repository("https://github.com/o/r.git"),
            Some(("o".into(), "r".into()))
        );
        assert_eq!(
            github_repository("git@github.com:o/r.git"),
            Some(("o".into(), "r".into()))
        );
        assert_eq!(github_repository("git@gitlab.com:o/r.git"), None);
    }
}
