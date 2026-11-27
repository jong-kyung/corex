mod agent;
mod cli;
mod config;
mod generation;
mod tui;
mod watcher;

use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::Parser;
use corex_core::repo::{Options, read_state, read_walkthrough_state};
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
    let options = Options {
        show_whitespace: config.show_whitespace,
    };
    let (state, source) = if cli.walkthrough {
        read_walkthrough_state(&target.repo, target.source.as_ref(), options)?
    } else {
        (
            read_state(&target.repo, target.source.as_ref(), options)?,
            target.source,
        )
    };
    // shortcut: a change in the moment between reading the review and this baseline goes
    // unnoticed; take the baseline first if that bites.
    let watcher =
        tui::watched(source.as_ref()).then(|| watcher::Watcher::start(state.root.clone()));
    let generator = match cli.walkthrough {
        true => {
            let settings = config
                .agent_settings(cli.agent, cli.model, cli.effort)
                .with_context(|| match &location {
                    Some(path) => format!(
                        "invalid agent settings in {} or the command line",
                        path.display()
                    ),
                    None => "invalid agent settings".to_owned(),
                })?;
            Some(generation::Generator {
                source: source.clone(),
                settings,
                custom_prompt: config.walkthrough_prompt.clone(),
                cache: generation::default_cache(),
            })
        }
        false => None,
    };

    // A walkthrough file must fit the diff it opens with, which the review then checks
    // again after each refresh.
    let narrative = match (&cli.walkthrough_file, generator) {
        (Some(path), _) => {
            let text = std::fs::read_to_string(path).context("Could not read walkthrough file")?;
            let input: serde_json::Value =
                serde_json::from_str(&text).context("Could not read walkthrough file")?;
            walkthrough::check_hunk_ids(&input, &state.files)
                .and_then(|()| walkthrough::normalize(&input, &state.files))
                .context("Walkthrough file could not be applied to this diff")?;
            tui::Narrative::File(input)
        }
        (None, Some(generator)) => tui::Narrative::Agent(generator),
        (None, None) => tui::Narrative::None,
    };
    let viewed = tui::viewed::Viewed::load(tui::viewed::Viewed::default_store(), &state.root);
    let label = describe(source.as_ref());
    let review = tui::Review {
        state,
        source,
        label,
    };
    tui::run(review, &config, keymap, narrative, viewed, watcher)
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
