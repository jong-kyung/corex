//! The user's `config.jsonc`, read from `$XDG_CONFIG_HOME/rexview` or `~/.config/rexview`.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use jsonc_parser::ParseOptions;
use jsonc_parser::cst::{CstInputValue, CstObject, CstRootNode};
use serde::Deserialize;

use crate::agent::{Agent, Settings};
use crate::tui::DiffStyle;
use crate::tui::highlight::Mode;
use crate::tui::keys::Binding;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    #[serde(rename = "$schema")]
    _schema: serde::de::IgnoredAny,
    /// The diff style rexview starts with.
    pub diff_style: DiffStyle,
    /// Whether diffs show whitespace-only changes. Off, as in Codiff, because it changes
    /// the hunk ids a walkthrough refers to.
    pub show_whitespace: bool,
    pub theme: Theme,
    pub walkthrough: Option<bool>,
    pub agent: Option<Agent>,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// Extra instructions for walkthroughs, such as the language to write in.
    pub walkthrough_prompt: Option<String>,
    pub review_comments_prefix: Option<String>,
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
    pub fn name(self) -> &'static str {
        match self {
            Theme::Auto => "auto",
            Theme::Dark => "dark",
            Theme::Light => "light",
        }
    }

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
    pub fn walkthrough(&self) -> bool {
        self.walkthrough.unwrap_or(true)
    }

    /// The agent settings, with the command line's choices over the config's. Codex uses
    /// its default model at medium effort, and Claude uses Sonnet, unless told otherwise.
    pub fn agent_settings(
        &self,
        agent: Option<Agent>,
        model: Option<String>,
        effort: Option<String>,
        available: impl Fn(Agent) -> bool,
    ) -> Result<Settings> {
        let configured = self
            .agent
            .unwrap_or_else(|| Agent::first_available(available));
        let agent = agent.unwrap_or(configured);
        // The settings' model and effort are their agent's, so another agent ignores them.
        let (model, effort) = if agent == configured {
            (
                model.or_else(|| self.model.clone()),
                effort.or_else(|| self.effort.clone()),
            )
        } else {
            (model, effort)
        };
        let (model, effort) = match agent {
            Agent::Codex => {
                let model = model.unwrap_or_else(|| CODEX_MODEL.to_owned());
                // Codiff knows other models' efforts, and leaves the rest to Codex.
                let effort = effort.or_else(|| (model == CODEX_MODEL).then(|| "medium".to_owned()));
                (Some(model), effort)
            }
            Agent::Claude | Agent::Pi => (model.or(default_model(agent).map(Into::into)), effort),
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

pub fn default_model(agent: Agent) -> Option<&'static str> {
    match agent {
        Agent::Codex => Some(CODEX_MODEL),
        Agent::Claude => Some("sonnet"),
        Agent::Pi => None,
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
    Some(base.join("rexview").join("config.jsonc"))
}

pub const TEMPLATE: &str = include_str!("../config.jsonc");

/// Writes the template at `path` when nothing is there, and says whether it did.
pub fn write_template(path: &Path) -> Result<bool> {
    if std::fs::symlink_metadata(path).is_ok() {
        return Ok(false);
    }
    if let Some(directory) = path.parent() {
        std::fs::create_dir_all(directory)
            .with_context(|| format!("Could not create {}", directory.display()))?;
    }
    crate::install::write(path, TEMPLATE)?;
    Ok(true)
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
    let mut json = text.as_bytes().to_vec();
    json_strip_comments::strip_slice(&mut json).context("a / that doesn't start a comment")?;
    // It blanks a block comment's line breaks too, which would move errors up.
    for (byte, original) in json.iter_mut().zip(text.bytes()) {
        if original == b'\n' {
            *byte = original;
        }
    }
    if json.iter().all(u8::is_ascii_whitespace) {
        return Ok(Config::default());
    }
    Ok(serde_json::from_slice(&json)?)
}

pub fn edit(text: &str, name: &str, value: Option<CstInputValue>) -> Result<String> {
    let root = CstRootNode::parse(text, &ParseOptions::default())
        .map_err(|error| anyhow::anyhow!("{error}"))?;
    set(&root.object_value_or_set(), name, value);
    Ok(root.to_string())
}

/// Sets the keys of `action` in `keys`, where no value leaves it its default keys, and
/// `keys` goes when nothing is left in it.
pub fn edit_keys(text: &str, action: &str, value: Option<CstInputValue>) -> Result<String> {
    let root = CstRootNode::parse(text, &ParseOptions::default())
        .map_err(|error| anyhow::anyhow!("{error}"))?;
    let settings = root.object_value_or_set();
    let keys = match &value {
        Some(_) => Some(settings.object_value_or_set("keys")),
        None => settings.object_value("keys"),
    };
    if let Some(keys) = keys {
        set(&keys, action, value);
        if keys.properties().is_empty()
            && let Some(setting) = settings.get("keys")
        {
            setting.remove();
        }
    }
    Ok(root.to_string())
}

fn set(object: &CstObject, name: &str, value: Option<CstInputValue>) {
    match (object.get(name), value) {
        (Some(setting), Some(value)) => setting.set_value(value),
        (Some(setting), None) => setting.remove(),
        (None, Some(value)) => {
            object.append(name, value);
        }
        (None, None) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_template_leaves_a_link_whose_file_is_gone() {
        let home = tempfile::TempDir::new().unwrap();
        let link = home.path().join("config.jsonc");
        std::os::unix::fs::symlink(home.path().join("gone.jsonc"), &link).unwrap();
        assert!(!write_template(&link).unwrap());
        assert!(link.is_symlink());
        assert!(!home.path().join("gone.jsonc").exists());
    }

    #[test]
    fn keys_go_into_their_own_object_which_goes_when_empty() {
        let text = "{\n  // Mine.\n  \"theme\": \"dark\",\n}\n";
        let text = edit_keys(text, "next_file", Some("x".into())).unwrap();
        let text = edit_keys(&text, "move_down", Some(vec!["j", "down"].into())).unwrap();
        let keys = parse(&text).unwrap().keys;
        assert_eq!(keys["next_file"], Binding::One("x".to_owned()));
        assert_eq!(
            keys["move_down"],
            Binding::Many(vec!["j".to_owned(), "down".to_owned()])
        );
        let text = edit_keys(&text, "next_file", None).unwrap();
        let text = edit_keys(&text, "move_down", None).unwrap();
        assert_eq!(text, "{\n  // Mine.\n  \"theme\": \"dark\",\n}\n");
    }

    #[test]
    fn an_edit_keeps_the_readers_comments() {
        let text =
            "{\n  // Mine.\n  \"agent\": \"pi\", // also mine\n  // \"theme\": \"auto\",\n}\n";
        let text = edit(text, "agent", Some("claude".into())).unwrap();
        let text = edit(&text, "show_whitespace", Some(true.into())).unwrap();
        assert_eq!(
            text,
            "{\n  // Mine.\n  \"agent\": \"claude\", // also mine\n  \"show_whitespace\": true,\n  // \"theme\": \"auto\",\n}\n"
        );
        assert_eq!(
            edit(&text, "agent", None).unwrap(),
            "{\n  // Mine.\n  \"show_whitespace\": true,\n  // \"theme\": \"auto\",\n}\n"
        );
        assert_eq!(
            edit("", "theme", Some("dark".into())).unwrap(),
            "{\n  \"theme\": \"dark\"\n}\n"
        );
    }

    #[test]
    fn finds_the_config_file() {
        let path =
            |xdg: Option<&str>, home: Option<&str>| path(xdg.map(Into::into), home.map(Into::into));
        assert_eq!(
            path(Some("/xdg"), Some("/home/me")),
            Some("/xdg/rexview/config.jsonc".into())
        );
        assert_eq!(
            path(Some("relative"), Some("/home/me")),
            Some("/home/me/.config/rexview/config.jsonc".into())
        );
        assert_eq!(
            path(Some(""), Some("/home/me")),
            Some("/home/me/.config/rexview/config.jsonc".into())
        );
        assert_eq!(path(None, None), None);
    }

    #[test]
    fn reads_keys_like_herdr() {
        let config = parse(
            r#"{
              // Each action takes one key or a list.
              "keys": {
                "next_file": ["n", "f"],
                "quit": "q", /* a trailing comma is fine */
              },
            }"#,
        )
        .unwrap();
        assert_eq!(
            config.keys["next_file"],
            Binding::Many(vec!["n".into(), "f".into()])
        );
        assert_eq!(config.keys["quit"], Binding::One("q".into()));
        assert!(
            parse(r#"{"ui": {"theme": "dark"}}"#)
                .unwrap_err()
                .to_string()
                .contains("unknown field")
        );
        assert!(parse("// nothing yet\n").unwrap().keys.is_empty());
    }

    #[test]
    fn reads_display_settings() {
        let config =
            parse(r#"{"diff_style": "unified", "show_whitespace": true, "theme": "light"}"#)
                .unwrap();
        assert_eq!(config.diff_style, DiffStyle::Unified);
        assert!(config.show_whitespace);
        assert_eq!(config.theme.mode(), Some(Mode::Light));

        let defaults = parse("").unwrap();
        assert_eq!(defaults.diff_style, DiffStyle::Split);
        assert!(!defaults.show_whitespace);
        assert_eq!(defaults.theme.mode(), None);

        let error = parse("// settings\n{\n  /* the\n  colors */ \"theme\": \"blue\"\n}")
            .unwrap_err()
            .to_string();
        assert!(error.contains("unknown variant `blue`"), "{error}");
        assert!(error.contains("line 4 column"), "{error}");
        let error = parse("{ / }").unwrap_err().to_string();
        assert!(error.contains("doesn't start a comment"), "{error}");
    }

    #[test]
    fn the_command_line_overrides_agent_settings() {
        let config = parse(r#"{"agent": "pi", "model": "gpt", "effort": "low"}"#).unwrap();
        let settings = |agent, model: Option<&str>, effort: Option<&str>| {
            config.agent_settings(agent, model.map(Into::into), effort.map(Into::into), |_| {
                true
            })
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
        let pi = settings(Some(Agent::Pi), None, None).unwrap();
        assert_eq!(
            (pi.model.as_deref(), pi.effort.as_deref()),
            (Some("gpt"), Some("low"))
        );
        // Pi's model and thinking level aren't Claude's.
        let claude = settings(Some(Agent::Claude), None, None).unwrap();
        assert_eq!(
            (claude.model.as_deref(), claude.effort.as_deref()),
            (Some("sonnet"), None)
        );
        let claude = settings(Some(Agent::Claude), Some("opus"), Some("max")).unwrap();
        assert_eq!(
            (claude.model.as_deref(), claude.effort.as_deref()),
            (Some("opus"), Some("max"))
        );

        let error = settings(Some(Agent::Claude), None, Some("off"))
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("claude does not take the effort \"off\""),
            "{error}"
        );
        assert!(parse(r#"{"agent": "opencode"}"#).is_err());
    }

    #[test]
    fn without_an_agent_the_first_installed_one_writes_with_the_settings() {
        let config = parse(r#"{"effort": "high"}"#).unwrap();
        let only = |installed: &'static [Agent]| move |agent| installed.contains(&agent);
        let pick = |agent, installed| config.agent_settings(agent, None, None, installed).unwrap();
        let claude = pick(None, only(&[Agent::Claude, Agent::Pi]));
        assert_eq!(
            (
                claude.agent,
                claude.model.as_deref(),
                claude.effort.as_deref()
            ),
            (Agent::Claude, Some("sonnet"), Some("high"))
        );
        assert_eq!(
            pick(None, only(&[Agent::Pi, Agent::Codex])).agent,
            Agent::Codex
        );
        let pi = pick(Some(Agent::Pi), only(&[Agent::Claude]));
        assert_eq!((pi.agent, pi.effort), (Agent::Pi, None));
    }

    #[test]
    fn codex_is_the_default_agent_with_codiffs_model() {
        let settings = |text: &str, model: Option<&str>| {
            parse(text)
                .unwrap()
                .agent_settings(None, model.map(Into::into), None, |_| false)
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
        let chosen = settings(r#"{"model": "gpt-5.5", "effort": "high"}"#, None);
        assert_eq!(
            (chosen.model.as_deref(), chosen.effort.as_deref()),
            (Some("gpt-5.5"), Some("high"))
        );
    }

    #[test]
    fn the_settings_file_rexview_writes_changes_nothing_and_names_every_setting() {
        assert_eq!(
            format!("{:?}", parse(TEMPLATE).unwrap()),
            format!("{:?}", Config::default())
        );
        let schema: serde_json::Value =
            serde_json::from_str(include_str!("../config.schema.json")).unwrap();
        for name in schema["properties"].as_object().unwrap().keys() {
            assert!(TEMPLATE.contains(&format!("\"{name}\":")), "{name}");
        }
        let uncommented: String = TEMPLATE
            .lines()
            .map(
                |line| match line.trim_start().strip_prefix("//").map(str::trim_start) {
                    Some(rest) if rest.starts_with('"') || rest.starts_with('}') => {
                        format!("{rest}\n")
                    }
                    _ => format!("{line}\n"),
                },
            )
            .collect();
        let config = parse(&uncommented).unwrap();
        assert_eq!(config.agent, Some(Agent::Codex));
        assert!(config.keys.contains_key("next_file"));
    }

    #[test]
    fn the_schema_matches_the_settings() {
        use crate::tui::keys::{Action, Keymap};
        use clap::ValueEnum;
        use serde::Deserialize;
        use serde_json::{Value, json};

        fn sorted<S: ToString>(items: impl IntoIterator<Item = S>) -> Vec<String> {
            let mut items: Vec<String> = items.into_iter().map(|item| item.to_string()).collect();
            items.sort();
            items
        }
        let schema: Value = serde_json::from_str(include_str!("../config.schema.json")).unwrap();
        let settings = &schema["properties"];
        let names = |object: &Value| sorted(object.as_object().unwrap().keys());
        let serde_expects = |text: &str| {
            let error = parse(text).unwrap_err().to_string();
            sorted(error.split('`').skip(3).step_by(2))
        };
        let choices = |setting: &Value| {
            sorted(
                setting["enum"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|choice| choice.as_str().unwrap()),
            )
        };

        assert_eq!(names(settings), serde_expects(r#"{"?": 0}"#));
        for name in ["diff_style", "theme", "agent"] {
            assert_eq!(
                choices(&settings[name]),
                serde_expects(&json!({ name: "?" }).to_string()),
                "{name}"
            );
        }
        for name in ["diff_style", "show_whitespace", "theme", "agent"] {
            let config = parse(&json!({ name: settings[name]["default"] }).to_string()).unwrap();
            assert_eq!(
                format!("{config:?}"),
                format!("{:?}", Config::default()),
                "{name}"
            );
        }
        let efforts: std::collections::BTreeSet<&str> = Agent::value_variants()
            .iter()
            .flat_map(|agent| agent.efforts().iter().copied())
            .collect();
        assert_eq!(choices(&settings["effort"]), sorted(efforts));
        // Each agent narrows the efforts to its own.
        for (rule, agent) in schema["allOf"]
            .as_array()
            .unwrap()
            .iter()
            .zip(Agent::value_variants())
        {
            assert_eq!(rule["if"]["properties"]["agent"]["const"], agent.name());
            assert_eq!(
                choices(&rule["then"]["properties"]["effort"]),
                sorted(agent.efforts()),
                "{}",
                agent.name()
            );
        }

        let keys = &settings["keys"]["properties"];
        assert_eq!(
            names(keys),
            sorted(Action::ALL.iter().map(|action| action.name()))
        );
        let keymap = Keymap::default();
        for action in Action::ALL {
            let key = &keys[action.name()];
            let default = match Binding::deserialize(&key["default"]).unwrap() {
                Binding::One(key) => vec![key],
                Binding::Many(keys) => keys,
            };
            assert_eq!(default, keymap.labels(action), "{}", action.name());
            let description = key["description"].as_str().unwrap().to_lowercase();
            assert!(
                description.starts_with(&action.description().to_lowercase()),
                "{}",
                action.name()
            );
        }
    }
}
