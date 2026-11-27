use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use clap::Parser;
use corex::cli::Cli;
use corex::repo::{Options, read_state};
use corex::source::parse_target;
use corex::walkthrough::{self, GUIDE};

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
    if cli.walkthrough_guide {
        print!("{GUIDE}");
        return Ok(());
    }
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

    bail!("reviewing is not implemented yet")
}
