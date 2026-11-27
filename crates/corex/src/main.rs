mod cli;
mod config;
mod tui;

use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use clap::Parser;
use corex_core::repo::{Options, read_state};
use corex_core::source::{Source, parse_target};
use corex_core::walkthrough;

use crate::cli::Cli;

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("corex: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<()> {
    let target = parse_target(&cli.target, &std::env::current_dir()?)?;

    if let Some(path) = &cli.walkthrough_file {
        let text = std::fs::read_to_string(path).context("Could not read walkthrough file")?;
        let input: serde_json::Value =
            serde_json::from_str(&text).context("Could not read walkthrough file")?;
        let state = read_state(&target.repo, target.source.as_ref(), Options::default())?;
        let walkthrough = walkthrough::check_hunk_ids(&input, &state.files)
            .and_then(|()| walkthrough::normalize(&input, &state.files))
            .context("Walkthrough file could not be applied to this diff")?;
        let stops: usize = walkthrough
            .chapters
            .iter()
            .map(|chapter| chapter.stops.len())
            .sum();
        println!(
            "Walkthrough \"{}\" applies to this diff: {} chapters, {stops} stops, {} support items.",
            walkthrough.title,
            walkthrough.chapters.len(),
            walkthrough.support.len()
        );
        return Ok(());
    }

    if cli.walkthrough {
        bail!("generating walkthroughs is not implemented yet");
    }
    let location = config::location();
    let config = location
        .as_deref()
        .map(config::load)
        .transpose()?
        .unwrap_or_default();
    let keymap = tui::keys::Keymap::new(&config.keys).with_context(|| match &location {
        Some(path) => format!("invalid {}", path.display()),
        None => "invalid config".to_owned(),
    })?;
    let state = read_state(&target.repo, target.source.as_ref(), Options::default())?;
    tui::run(
        state,
        describe(target.source.as_ref()),
        tui::DiffStyle::Split,
        keymap,
    )
}

/// Names the review source for the top bar.
fn describe(source: Option<&Source>) -> String {
    match source {
        None => "Local changes".to_owned(),
        Some(Source::Commit(reference)) => format!("Commit {reference}"),
        Some(Source::Range {
            base,
            head,
            symmetric,
        }) => {
            format!("{base}{}{head}", if *symmetric { "..." } else { ".." })
        }
        Some(Source::Branch(reference)) => format!("Branch against {reference} with local changes"),
    }
}
