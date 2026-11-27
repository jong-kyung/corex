use std::path::PathBuf;

use clap::{Parser, ValueEnum};

/// Review Git changes with narrative LLM walkthroughs inside Rex.
#[derive(Debug, Parser)]
#[command(name = "corex", version)]
pub struct Cli {
    /// What to review: a repository path, a commit, a branch, a `base..head` range,
    /// or a pull request as `pr 75`, `#75`, or a URL. Defaults to local changes.
    #[arg(value_name = "TARGET")]
    pub target: Vec<String>,

    /// Start an LLM walkthrough; use HEAD when there are no local changes.
    #[arg(short, long)]
    pub walkthrough: bool,

    /// Open a pre-authored narrative walkthrough JSON file.
    #[arg(long, value_name = "PATH", conflicts_with = "walkthrough")]
    pub walkthrough_file: Option<PathBuf>,

    /// Print the narrative walkthrough authoring guide and schema, then exit.
    #[arg(long, exclusive = true)]
    pub walkthrough_guide: bool,

    /// Override the agent backend for this session.
    #[arg(long, value_enum)]
    pub agent: Option<Agent>,

    /// Override the model for the selected agent backend.
    #[arg(long)]
    pub model: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Agent {
    Claude,
    Pi,
}
