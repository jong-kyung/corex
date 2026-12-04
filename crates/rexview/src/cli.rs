use std::path::PathBuf;

use clap::Parser;

use crate::agent::Agent;
use crate::config::Config;

/// Review Git changes with narrative LLM walkthroughs inside Rex.
#[derive(Debug, Parser)]
#[command(
    name = "rexview",
    version,
    // An option given again, such as by Rex's settings and then the words typed, takes
    // its last value.
    args_override_self = true,
    after_help = "\
Commands:
  install                      Open rexview from Rex with shift+cmd+r, and offer the
                               agent skill that opens walkthroughs there
  uninstall                    Stop opening rexview from Rex, keeping the skill without Rex
  skill [--remove]             Offer the agent skill that writes walkthroughs for
                               rexview, or remove it
  settings                     Change the settings in config.jsonc
  upgrade [VERSION] [--check]  Replace rexview with its latest release, or with VERSION;
                               --check only says whether a newer one is out
  implode [--yes]              Remove rexview and everything it keeps"
)]
pub struct Cli {
    /// What to review: a repository path, a commit, a branch, a `base..head` range,
    /// or a pull request as `pr 75`, `#75`, or a URL. Defaults to local changes.
    #[arg(value_name = "TARGET")]
    pub target: Vec<String>,

    /// Start an LLM walkthrough, even with the walkthrough setting off; use HEAD when
    /// there are no local changes.
    #[arg(short, long, overrides_with = "no_walkthrough")]
    pub walkthrough: bool,

    /// Open without a walkthrough this time.
    #[arg(long, overrides_with = "walkthrough")]
    pub no_walkthrough: bool,

    /// Open a pre-authored narrative walkthrough JSON file.
    #[arg(long, value_name = "PATH", conflicts_with = "walkthrough")]
    pub walkthrough_file: Option<PathBuf>,

    /// Check that the walkthrough file fits the diff, and exit.
    #[arg(long, requires = "walkthrough_file")]
    pub check: bool,

    /// Open in this terminal, rather than in a pane of its own when run in Rex.
    #[arg(long)]
    pub here: bool,

    /// The Rex block rexview was opened from, which takes its comments when an agent runs
    /// there. Rex's actions pass it.
    #[arg(long, value_name = "BLOCK", hide = true)]
    pub from_block: Option<String>,

    /// Print how to write a walkthrough file, with its JSON schema, and exit.
    #[arg(long, exclusive = true)]
    pub walkthrough_guide: bool,

    /// Override the agent backend for this session.
    #[arg(long, value_enum)]
    pub agent: Option<Agent>,

    /// Override the model for the selected agent backend.
    #[arg(long)]
    pub model: Option<String>,

    /// Override the effort: Codex's or Claude's reasoning effort, or Pi's thinking level.
    #[arg(long)]
    pub effort: Option<String>,
}

impl Cli {
    /// Whether the agent writes a walkthrough: when asked with -w, or by the setting when
    /// no walkthrough file is given and an agent is installed to write it, since the
    /// setting is on unless turned off.
    pub fn writes_walkthrough(&self, config: &Config, any_agent: impl FnOnce() -> bool) -> bool {
        self.walkthrough
            || (!self.no_walkthrough
                && self.walkthrough_file.is_none()
                && config.walkthrough()
                && any_agent())
    }
}

#[cfg(test)]
mod tests {
    use clap::{CommandFactory, Parser};

    use super::{Agent, Cli};

    fn parse(args: &[&str]) -> Result<Cli, clap::Error> {
        Cli::try_parse_from(std::iter::once("rexview").chain(args.iter().copied()))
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
    fn the_setting_writes_a_walkthrough_unless_told_otherwise() {
        let writes = |args: &[&str], config: &str, any_agent: bool| {
            parse(args)
                .unwrap()
                .writes_walkthrough(&crate::config::parse(config).unwrap(), || any_agent)
        };
        assert!(writes(&[], "{}", true));
        assert!(!writes(&[], "{}", false));
        assert!(!writes(&["--no-walkthrough"], "{}", true));
        assert!(!writes(&["--walkthrough-file", "w.json"], "{}", true));
        assert!(!writes(&[], r#"{"walkthrough": false}"#, true));
        assert!(writes(&["-w"], r#"{"walkthrough": false}"#, false));
        assert!(writes(&["--no-walkthrough", "-w"], "{}", true));
        assert!(!writes(&["-w", "--no-walkthrough"], "{}", true));
    }

    #[test]
    fn rejects_conflicting_walkthrough_sources() {
        assert!(parse(&["-w", "--walkthrough-file", "w.json"]).is_err());
        assert!(parse(&["--agent", "opencode"]).is_err());
    }
}
