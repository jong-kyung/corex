//! The user's `config.toml`, read from `$XDG_CONFIG_HOME/corex` or `~/.config/corex`.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;

use crate::tui::keys::Binding;

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Action names mapped to keys, in herdr's format.
    pub keys: HashMap<String, Binding>,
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
    Some(base.join("corex").join("config.toml"))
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
            Some("/xdg/corex/config.toml".into())
        );
        assert_eq!(
            path(Some("relative"), Some("/home/me")),
            Some("/home/me/.config/corex/config.toml".into())
        );
        assert_eq!(
            path(Some(""), Some("/home/me")),
            Some("/home/me/.config/corex/config.toml".into())
        );
        assert_eq!(path(None, None), None);
    }

    #[test]
    fn reads_keys_like_herdr() {
        let config = parse(
            r#"
            # Letter chords also bind the Hangul jamo on the same key.
            [keys]
            next_file = ["n", "ㅜ"]
            quit = "q"
            "#,
        )
        .unwrap();
        assert_eq!(
            config.keys["next_file"],
            Binding::Many(vec!["n".into(), "ㅜ".into()])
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
}
