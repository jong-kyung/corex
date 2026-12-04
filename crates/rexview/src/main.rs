mod agent;
mod ask;
mod cli;
mod config;
mod editor;
mod generation;
mod install;
mod rex;
mod settings;
mod tui;
mod upgrade;
mod viewed_sync;
mod watcher;

use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::Parser;
use rexview_core::repo::{Options, read_state, read_walkthrough_state};
use rexview_core::source::{Source, parse_target};

use crate::cli::Cli;

#[tokio::main]
async fn main() -> ExitCode {
    // A branch named `install` is still reviewed as `rexview refs/heads/install`.
    // Arguments needn't be UTF-8, such as the path of a walkthrough file.
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let ran = match args.iter().map(|arg| arg.to_str()).collect::<Vec<_>>()[..] {
        [Some("install")] => install::install(),
        [Some("uninstall")] => install::uninstall(),
        [Some("skill")] => install::skill(),
        [Some("skill"), Some("--remove")] => install::remove_skill_command(),
        [Some("settings")] => settings::run(None),
        // Rex's window gets the file of the review that opens it, whatever its environment.
        [Some("settings"), Some(path)] if !path.starts_with('-') => {
            settings::run(Some(path.into()))
        }
        [Some("implode")] => install::implode(false),
        [Some("implode"), Some("--yes" | "-y")] => install::implode(true),
        [Some("upgrade"), ref rest @ ..] if rest.len() <= 2 => upgrade_command(rest),
        _ => run(Cli::parse()).await,
    };
    match ran {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("rexview: {}", tui::text::printable(&format!("{error:#}")));
            ExitCode::FAILURE
        }
    }
}

/// `rexview upgrade [VERSION] [--check]`.
fn upgrade_command(args: &[Option<&str>]) -> Result<()> {
    const USAGE: &str = "Usage: rexview upgrade [VERSION] [--check]";
    let mut version = None;
    let mut check = false;
    for arg in args {
        match arg {
            Some("--help" | "-h") => {
                println!(
                    "{USAGE}\n\nReplaces rexview with its latest release, or with VERSION, such as 0.2.0.\n--check only says whether a newer one is out."
                );
                return Ok(());
            }
            Some("--check") => check = true,
            Some(arg) if !arg.starts_with('-') && version.is_none() => version = Some(*arg),
            _ => anyhow::bail!(USAGE),
        }
    }
    upgrade::upgrade(version, check)
}

async fn run(cli: Cli) -> Result<()> {
    if cli.walkthrough_guide {
        print!("{}", include_str!("walkthrough-guide.md"));
        return Ok(());
    }
    // Run in a terminal of Rex, the review opens in a pane of its own, as Rex's action
    // opens it, and this terminal is free again. A pane the action opened says so with
    // --here, or with --from-block from an older action, and a Rex without the action
    // leaves the review here.
    let cwd = std::env::current_dir()?;
    if rex::own_block().is_some()
        && !cli.here
        && !cli.check
        && cli.from_block.is_none()
        && rex::open_review(&cwd).is_ok()
    {
        return Ok(());
    }
    let target = parse_target(&cli.target, &cwd).await?;
    let location = config::location();
    let config = location
        .as_deref()
        .map(config::load)
        .transpose()?
        .unwrap_or_default();
    let options = Options {
        show_whitespace: config.show_whitespace,
    };
    let walkthrough =
        cli.writes_walkthrough(&config, || agent::Agent::any_available(agent::available));
    let (state, source) = if walkthrough {
        read_walkthrough_state(&target.repo, target.source.as_ref(), options).await?
    } else {
        let state = read_state(&target.repo, target.source.as_ref(), options).await?;
        (state, target.source)
    };
    if cli.check
        && let Some(path) = &cli.walkthrough_file
    {
        tui::read_walkthrough_file(path, &state).await?;
        println!("Every hunk id resolves in this diff.");
        return Ok(());
    }
    let keymap = tui::keys::Keymap::new(&config.keys).with_context(|| match &location {
        Some(path) => format!("invalid {}", path.display()),
        None => "invalid config".to_owned(),
    })?;
    // shortcut: a change in the moment between reading the review and this baseline goes
    // unnoticed; take the baseline first if that bites.
    let watcher = match tui::watched(source.as_ref()) {
        true => Some(watcher::Watcher::start(state.root.clone()).await),
        false => None,
    };
    // The agent writes walkthroughs with -w or Rex's key and answers questions either way.
    let settings = config
        .agent_settings(
            cli.agent,
            cli.model.clone(),
            cli.effort.clone(),
            agent::available,
        )
        .with_context(|| match &location {
            Some(path) => format!(
                "invalid agent settings in {} or the command line",
                path.display()
            ),
            None => "invalid agent settings".to_owned(),
        })?;
    let generator = walkthrough.then(|| generation::Generator {
        source: source.clone(),
        settings: settings.clone(),
        custom_prompt: config.walkthrough_prompt.clone(),
        cache: generation::default_cache(),
    });

    // A walkthrough file must fit the diff it opens with, which the review then checks
    // again after each refresh.
    let narrative = match (&cli.walkthrough_file, generator) {
        (Some(path), _) => {
            tui::read_walkthrough_file(path, &state).await?;
            tui::Narrative::File(path.clone())
        }
        (None, Some(generator)) => tui::Narrative::Agent(generator),
        (None, None) => tui::Narrative::None,
    };
    let viewed = tui::viewed::Viewed::load(tui::viewed::Viewed::default_store(), &state.root);
    let label = describe(source.as_ref(), &state);
    let review = tui::Review {
        state,
        source,
        label,
        from_block: cli.from_block,
    };
    let setup = tui::Setup {
        config,
        config_path: location,
        overrides: tui::Overrides {
            agent: cli.agent,
            model: cli.model,
            effort: cli.effort,
        },
        settings,
    };
    // The Rex app gives focus back to the block its palette opened over once the
    // palette closes, after Rex's action opened this pane, so the pane takes it back.
    if let Some(own) = rex::own_block().filter(|_| review.from_block.is_some() || cli.zoom) {
        let (from, zoom) = (review.from_block.clone(), cli.zoom);
        std::thread::spawn(move || rex::focus(&own, from.as_deref(), zoom));
    }
    tui::run(review, setup, keymap, narrative, viewed, watcher).await
}

/// Names the review source for the top bar.
fn describe(source: Option<&Source>, state: &rexview_core::repo::ReviewState) -> String {
    if let Some(pull_request) = &state.pull_request {
        return format!(
            "PR #{}: {}",
            pull_request.reference.number, pull_request.title
        );
    }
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
        Some(Source::PullRequest(reference)) => format!("PR #{}", reference.number),
    }
}
