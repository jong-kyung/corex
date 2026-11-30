//! The user's `config.toml`, read from `$XDG_CONFIG_HOME/rexview` or `~/.config/rexview`.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;

use crate::agent::{Agent, Settings};
use crate::tui::DiffStyle;
use crate::tui::highlight::Mode;
use crate::tui::keys::Binding;

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// The diff style rexview starts with.
    pub diff_style: DiffStyle,
    /// Whether diffs show whitespace-only changes. Off, as in Codiff, because it changes
    /// the hunk ids a walkthrough refers to.
    pub show_whitespace: bool,
    pub theme: Theme,
    /// The agent that writes walkthroughs, and the model and effort each one uses.
    pub agent: Agent,
    pub codex_model: Option<String>,
    pub codex_effort: Option<String>,
    pub claude_model: Option<String>,
    pub claude_effort: Option<String>,
    pub pi_model: Option<String>,
    pub pi_thinking: Option<String>,
    /// Extra instructions for walkthroughs, such as the language to write in.
    pub walkthrough_prompt: Option<String>,
    /// Action names mapped to keys, in herdr's format.
    pub keys: HashMap<String, Binding>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    /// Follow the terminal's background.
    #[default]
    Auto,
    Dark,
    Light,
}

impl Theme {
    /// The color mode to draw with, or `None` to ask the terminal.
    pub fn mode(self) -> Option<Mode> {
        match self {
            Theme::Auto => None,
            Theme::Dark => Some(Mode::Dark),
            Theme::Light => Some(Mode::Light),
        }
    }
}

/// Codex's model unless told otherwise, as in Codiff.
const CODEX_MODEL: &str = "gpt-6.1-terra";

impl Config {
    /// The agent settings, with the command line's choices over the config's. As in
    /// Codiff, Codex uses its default model at medium effort, and Claude uses Sonnet,
    /// unless told otherwise.
    pub fn agent_settings(
        &self,
        agent: Option<Agent>,
        model: Option<String>,
        effort: Option<String>,
    ) -> Result<Settings> {
        let agent = agent.unwrap_or(self.agent);
        let (model, effort) = match agent {
            Agent::Codex => {
                let model = model
                    .or_else(|| self.codex_model.clone())
                    .unwrap_or_else(|| CODEX_MODEL.to_owned());
                // Codiff knows other models' efforts, and leaves the rest to Codex.
                let effort = effort
                    .or_else(|| self.codex_effort.clone())
                    .or_else(|| (model == CODEX_MODEL).then(|| "medium".to_owned()));
                (Some(model), effort)
            }
            Agent::Claude => (
                model
                    .or_else(|| self.claude_model.clone())
                    .or(Some("sonnet".into())),
                effort.or_else(|| self.claude_effort.clone()),
            ),
            Agent::Pi => (
                model.or_else(|| self.pi_model.clone()),
                effort.or_else(|| self.pi_thinking.clone()),
            ),
        };
        if let Some(effort) = &effort
            && !agent.efforts().contains(&effort.as_str())
        {
            anyhow::bail!(
                "{} does not take the effort \"{effort}\"; use one of {}",
                agent.name(),
                agent.efforts().join(", ")
            );
        }
        Ok(Settings {
            agent,
            model,
            effort,
        })
    }
}

/// Where the config file lives. An `XDG_CONFIG_HOME` that is empty or relative is
/// ignored, as the XDG specification asks.
pub fn path(xdg_config_home: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    let xdg = xdg_config_home
        .map(PathBuf::from)
        .filter(|path| path.is_absolute());
    let base = xdg.or_else(|| {
        home.filter(|home| !home.is_empty())
            .map(|home| Path::new(&home).join(".config"))
    })?;
    Some(base.join("rexview").join("config.toml"))
}

/// The config file for this process's environment.
pub fn location() -> Option<PathBuf> {
    path(
        std::env::var_os("XDG_CONFIG_HOME"),
        std::env::var_os("HOME"),
    )
}

/// Reads the config file at `path`, or the defaults when there is none.
pub fn load(path: &Path) -> Result<Config> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Config::default()),
        Err(error) => {
            return Err(error).with_context(|| format!("could not read {}", path.display()));
        }
    };
    parse(&text).with_context(|| format!("invalid {}", path.display()))
}

pub fn parse(text: &str) -> Result<Config> {
    Ok(toml::from_str(text)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_config_file() {
        let path =
            |xdg: Option<&str>, home: Option<&str>| path(xdg.map(Into::into), home.map(Into::into));
        assert_eq!(
            path(Some("/xdg"), Some("/home/me")),
            Some("/xdg/rexview/config.toml".into())
        );
        assert_eq!(
            path(Some("relative"), Some("/home/me")),
            Some("/home/me/.config/rexview/config.toml".into())
        );
        assert_eq!(
            path(Some(""), Some("/home/me")),
            Some("/home/me/.config/rexview/config.toml".into())
        );
        assert_eq!(path(None, None), None);
    }

    #[test]
    fn reads_keys_like_herdr() {
        let config = parse(
            r#"
            # Each action takes one key or a list.
            [keys]
            next_file = ["n", "f"]
            quit = "q"
            "#,
        )
        .unwrap();
        assert_eq!(
            config.keys["next_file"],
            Binding::Many(vec!["n".into(), "f".into()])
        );
        assert_eq!(config.keys["quit"], Binding::One("q".into()));
        assert!(
            parse("[ui]\ntheme = \"dark\"\n")
                .unwrap_err()
                .to_string()
                .contains("unknown field")
        );
        assert!(parse("").unwrap().keys.is_empty());
    }

    #[test]
    fn reads_display_settings() {
        let config =
            parse("diff_style = \"unified\"\nshow_whitespace = true\ntheme = \"light\"\n").unwrap();
        assert_eq!(config.diff_style, DiffStyle::Unified);
        assert!(config.show_whitespace);
        assert_eq!(config.theme.mode(), Some(Mode::Light));

        let defaults = parse("").unwrap();
        assert_eq!(defaults.diff_style, DiffStyle::Split);
        assert!(!defaults.show_whitespace);
        assert_eq!(defaults.theme.mode(), None);

        let error = format!("{:#}", parse("theme = \"blue\"\n").unwrap_err());
        assert!(error.contains("unknown variant `blue`"), "{error}");
    }

    #[test]
    fn the_command_line_overrides_agent_settings() {
        let config = parse(
            "agent = \"pi\"\npi_model = \"gpt\"\npi_thinking = \"low\"\nclaude_effort = \"high\"\n",
        )
        .unwrap();
        let settings = |agent, model: Option<&str>, effort: Option<&str>| {
            config.agent_settings(agent, model.map(Into::into), effort.map(Into::into))
        };
        let pi = settings(None, None, None).unwrap();
        assert_eq!(
            (pi.agent, pi.model.as_deref(), pi.effort.as_deref()),
            (Agent::Pi, Some("gpt"), Some("low"))
        );
        let pi = settings(None, Some("other"), Some("off")).unwrap();
        assert_eq!(
            (pi.model.as_deref(), pi.effort.as_deref()),
            (Some("other"), Some("off"))
        );
        let claude = settings(Some(Agent::Claude), None, None).unwrap();
        assert_eq!(
            (claude.model.as_deref(), claude.effort.as_deref()),
            (Some("sonnet"), Some("high"))
        );

        let error = settings(Some(Agent::Claude), None, Some("off"))
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("claude does not take the effort \"off\""),
            "{error}"
        );
        assert!(parse("agent = \"opencode\"\n").is_err());
    }

    #[test]
    fn codex_is_the_default_agent_with_codiffs_model() {
        let settings = |text: &str, model: Option<&str>| {
            parse(text)
                .unwrap()
                .agent_settings(None, model.map(Into::into), None)
                .unwrap()
        };
        let codex = settings("", None);
        assert_eq!(
            (codex.agent, codex.model.as_deref(), codex.effort.as_deref()),
            (Agent::Codex, Some("gpt-6.1-terra"), Some("medium"))
        );
        // Another model's effort is Codex's to choose, unless the settings name one.
        let other = settings("", Some("gpt-5.5"));
        assert_eq!(
            (other.model.as_deref(), other.effort),
            (Some("gpt-5.5"), None)
        );
        let chosen = settings("codex_model = \"gpt-5.5\"\ncodex_effort = \"high\"\n", None);
        assert_eq!(
            (chosen.model.as_deref(), chosen.effort.as_deref()),
            (Some("gpt-5.5"), Some("high"))
        );
    }
}
