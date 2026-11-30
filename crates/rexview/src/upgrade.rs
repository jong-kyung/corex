//! `rexview upgrade`, which replaces rexview with a release from GitHub, and the check for
//! a newer release that the review shows at the bottom.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::install::{Origin, running};

/// rexview's releases on GitHub, which `REXVIEW_RELEASES_URL` can replace.
const RELEASES: &str = "https://api.github.com/repos/jong-kyung/rexview/releases";
const BREW_UPGRADE: &str = "brew upgrade jong-kyung/tap/rexview";
/// The most a release's description, archive, or rexview may take, in bytes.
const MAX_METADATA: u64 = 1 << 20;
const MAX_ARCHIVE: u64 = 64 << 20;
const MAX_BINARY: u64 = 128 << 20;
/// How often the review looks for a newer release.
const CHECK_EVERY: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
}

/// The name of this machine's release archive.
fn archive_name() -> Result<String> {
    let machine = match std::env::consts::ARCH {
        "aarch64" => "aarch64",
        "x86_64" => "x86_64",
        other => bail!("rexview has no release for {other}."),
    };
    let system = match std::env::consts::OS {
        "macos" => "apple-darwin",
        "linux" => "unknown-linux-musl",
        other => bail!("rexview has no release for {other}."),
    };
    Ok(format!("rexview-{machine}-{system}.tar.gz"))
}

fn current() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).expect("the package version is semantic")
}

fn agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .user_agent(concat!("rexview/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

/// The body at `url`, refused past `limit` bytes.
fn get(agent: &ureq::Agent, url: &str, limit: u64) -> Result<Vec<u8>> {
    let mut response = agent
        .get(url)
        .call()
        .with_context(|| format!("Could not download {url}"))?;
    response
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .with_context(|| format!("Could not download {url}"))
}

/// The latest release, or the one of `version`, with its version.
fn release(agent: &ureq::Agent, version: Option<&Version>) -> Result<(Version, Release)> {
    let releases = std::env::var("REXVIEW_RELEASES_URL")
        .ok()
        .filter(|url| !url.is_empty())
        .unwrap_or_else(|| RELEASES.to_owned());
    let url = match version {
        Some(version) => format!("{releases}/tags/v{version}"),
        None => format!("{releases}/latest"),
    };
    let body = get(agent, &url, MAX_METADATA).map_err(|error| {
        match error.downcast_ref::<ureq::Error>() {
            Some(ureq::Error::StatusCode(404)) => match version {
                Some(version) => anyhow::anyhow!("rexview has no release {version}."),
                None => anyhow::anyhow!("rexview has no release yet."),
            },
            _ => error,
        }
    })?;
    let release: Release = serde_json::from_slice(&body)
        .context("GitHub answered with something other than a release.")?;
    let found = Version::parse(release.tag_name.trim_start_matches('v'))
        .with_context(|| format!("The release's tag {} isn't a version.", release.tag_name))?;
    // A mirror in error, or one that sends every tag to the latest, mustn't install
    // another version than the one asked for.
    if let Some(version) = version
        && found != *version
    {
        bail!("Asked for rexview {version}, but the release found is {found}.");
    }
    Ok((found, release))
}

/// Replaces rexview with the latest release, or with the one of `version`, or with
/// `check` says whether there is a newer one.
pub fn upgrade(version: Option<&str>, check: bool) -> Result<()> {
    let wanted = version
        .map(|version| Version::parse(version.trim_start_matches('v')))
        .transpose()
        .context("The version must be semantic, such as 0.2.0")?;
    let running = running()?;
    // Where rexview came from decides before GitHub is asked, which it may not answer.
    if !check {
        match running.origin {
            Origin::Build => bail!(
                "This rexview is a build in {}, so build the new one instead.",
                running.file.display()
            ),
            Origin::Homebrew => {
                println!("Homebrew installed rexview, so run `{BREW_UPGRADE}`.");
                return Ok(());
            }
            Origin::Direct => {}
        }
    }
    let agent = agent(Duration::from_secs(300));
    let (version, release) = release(&agent, wanted.as_ref())?;
    let current = current();
    // Only a version asked for goes back, as a prerelease installed may be newer than
    // the latest release.
    if wanted.is_none() && version <= current {
        println!("No release is newer than rexview {current}.");
        return Ok(());
    }
    if check {
        let command = match running.origin {
            Origin::Homebrew => BREW_UPGRADE,
            _ => "rexview upgrade",
        };
        match version > current {
            true => println!("rexview {version} is out, and this is {current}. Run `{command}`."),
            // Only when a version is asked for.
            false => println!("rexview {version} isn't newer than rexview {current}."),
        }
        return Ok(());
    }
    if version == current {
        println!("rexview {current} is already installed.");
        return Ok(());
    }
    replace(&agent, &release, &version, &running.file)?;
    println!("Replaced rexview {current} with {version}.");
    Ok(())
}

/// Downloads this machine's archive of `release`, checks it, and puts its rexview in
/// place of `file` once it runs and says it is `version`.
fn replace(agent: &ureq::Agent, release: &Release, version: &Version, file: &Path) -> Result<()> {
    let name = archive_name()?;
    let url = |name: &str| {
        release
            .assets
            .iter()
            .find(|asset| asset.name == name)
            .map(|asset| asset.browser_download_url.clone())
            .with_context(|| format!("The release has no {name}."))
    };
    let archive = get(agent, &url(&name)?, MAX_ARCHIVE)?;
    // One file has every archive's checksum, a line of the checksum and the name.
    let sums = get(agent, &url("rexview-checksum.txt")?, MAX_METADATA)?;
    let expected = String::from_utf8_lossy(&sums)
        .lines()
        .find_map(
            |line| match line.split_whitespace().collect::<Vec<_>>()[..] {
                [sum, file] if file == name => Some(sum.to_lowercase()),
                _ => None,
            },
        )
        .with_context(|| format!("The release's checksums have none of {name}."))?;
    let actual: String = Sha256::digest(&archive)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if actual != expected {
        bail!("{name} doesn't match its checksum, so rexview stays as it is.");
    }
    let binary = extract(&archive)?;

    // Written beside rexview, so moving it into place is one rename on one file system,
    // and a running rexview keeps its file until it quits.
    let directory = file.parent().context("rexview has no directory.")?;
    let mut staged = tempfile::Builder::new()
        .prefix(".rexview-")
        .tempfile_in(directory)
        .with_context(|| format!("Could not write in {}", directory.display()))?;
    staged.write_all(&binary)?;
    std::fs::set_permissions(
        staged.path(),
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )?;
    // Closed first, since a file still open for writing can't run.
    let staged = staged.into_temp_path();
    let said = Command::new(&staged)
        .arg("--version")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned());
    let Some(said) = said else {
        bail!("The new rexview doesn't run here, so rexview stays as it is.");
    };
    // A release must hold the rexview it names, which a mistake in publishing could break.
    if said != format!("rexview {version}") {
        bail!("The release of {version} holds {said}, so rexview stays as it is.");
    }
    staged
        .persist(file)
        .with_context(|| format!("Could not replace {}", file.display()))?;
    Ok(())
}

/// The rexview in a release archive.
fn extract(archive: &[u8]) -> Result<Vec<u8>> {
    let mut entries = tar::Archive::new(flate2::read::GzDecoder::new(archive));
    for entry in entries.entries()? {
        let mut entry = entry?;
        let is_rexview = entry.header().entry_type().is_file()
            && entry.path()?.file_name() == Some("rexview".as_ref());
        if is_rexview {
            let mut binary = Vec::new();
            entry
                .by_ref()
                .take(MAX_BINARY + 1)
                .read_to_end(&mut binary)?;
            if binary.len() as u64 > MAX_BINARY {
                bail!("The rexview in the release is too large.");
            }
            return Ok(binary);
        }
    }
    bail!("The release's archive has no rexview.")
}

/// When the review last looked for a release, and what it found.
#[derive(Serialize, Deserialize)]
struct Checked {
    at: u64,
    latest: Option<String>,
}

fn checked_path() -> Option<PathBuf> {
    Some(
        crate::generation::default_cache()?
            .parent()?
            .join("upgrade.json"),
    )
}

/// Looks for a newer release in the background, at most once a day, and sends what the
/// review should say about it. Nothing comes for a build, or with
/// `REXVIEW_NO_UPDATE_CHECK` set.
pub fn check_in_background() -> Option<Receiver<String>> {
    if std::env::var_os("REXVIEW_NO_UPDATE_CHECK").is_some_and(|value| !value.is_empty()) {
        return None;
    }
    let origin = running().ok()?.origin;
    if origin == Origin::Build {
        return None;
    }
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let Some(latest) = latest_checked() else {
            return;
        };
        if latest > current() {
            let command = match origin {
                Origin::Homebrew => BREW_UPGRADE,
                _ => "rexview upgrade",
            };
            let _ = sender.send(format!("rexview {latest} is out: {command}"));
            crate::tui::WAKE.notify_one();
        }
    });
    Some(receiver)
}

/// The latest release as last seen, looked up again once a day. The time of a look is
/// saved before it, so a look that fails waits a day too.
fn latest_checked() -> Option<Version> {
    let path = checked_path();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    let saved: Option<Checked> = path
        .as_ref()
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|text| serde_json::from_slice(&text).ok());
    let parse = |latest: &Option<String>| latest.as_deref().and_then(|v| Version::parse(v).ok());
    if let Some(saved) = &saved
        && now.saturating_sub(saved.at) < CHECK_EVERY.as_secs()
    {
        return parse(&saved.latest);
    }
    let save = |checked: &Checked| {
        if let Some(path) = &path {
            let _ = std::fs::create_dir_all(path.parent()?);
            let _ = std::fs::write(path, serde_json::to_vec(checked).ok()?);
        }
        Some(())
    };
    let before = saved.and_then(|saved| saved.latest);
    save(&Checked {
        at: now,
        latest: before.clone(),
    });
    let latest = release(&agent(Duration::from_secs(10)), None)
        .ok()
        .map(|(version, _)| version.to_string())
        .or(before);
    save(&Checked {
        at: now,
        latest: latest.clone(),
    });
    parse(&latest)
}
