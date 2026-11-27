use clap::{CommandFactory, Parser};
use corex::cli::{Agent, Cli};

fn parse(args: &[&str]) -> Result<Cli, clap::Error> {
    Cli::try_parse_from(std::iter::once("corex").chain(args.iter().copied()))
}

#[test]
fn help_text() {
    insta::assert_snapshot!(Cli::command().render_help().to_string());
}

#[test]
fn defaults_to_local_changes_without_walkthrough() {
    let cli = parse(&[]).unwrap();
    assert!(cli.target.is_empty());
    assert!(!cli.walkthrough);
    assert_eq!(cli.agent, None);
}

#[test]
fn keeps_multi_word_targets_in_order() {
    let cli = parse(&["-w", "pr", "75", "--agent", "pi"]).unwrap();
    assert_eq!(cli.target, ["pr", "75"]);
    assert!(cli.walkthrough);
    assert_eq!(cli.agent, Some(Agent::Pi));
}

#[test]
fn rejects_conflicting_walkthrough_sources() {
    assert!(parse(&["-w", "--walkthrough-file", "w.json"]).is_err());
    assert!(parse(&["--walkthrough-guide", "HEAD"]).is_err());
    assert!(parse(&["--agent", "codex"]).is_err());
}
