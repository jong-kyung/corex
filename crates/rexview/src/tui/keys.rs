//! Key bindings in herdr's format: an action maps to one key or a list of keys, as in
//! `move_down = ["j", "down"]`.

use std::collections::HashMap;

use anyhow::{Result, anyhow, bail};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde::Deserialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    MoveDown,
    MoveUp,
    ScrollLeft,
    ScrollRight,
    HalfPageDown,
    HalfPageUp,
    PageDown,
    PageUp,
    Top,
    Bottom,
    NextFile,
    PreviousFile,
    SearchDiffs,
    NextHunk,
    PreviousHunk,
    ToggleViewed,
    ToggleCollapse,
    Refresh,
    Ask,
    SwitchSide,
    Comment,
    DeleteComment,
    SubmitReview,
    SendComments,
    OpenSettings,
    ToggleFocus,
    Help,
    Quit,
}

impl Action {
    pub const ALL: [Action; 28] = [
        Action::MoveDown,
        Action::MoveUp,
        Action::ScrollLeft,
        Action::ScrollRight,
        Action::HalfPageDown,
        Action::HalfPageUp,
        Action::PageDown,
        Action::PageUp,
        Action::Top,
        Action::Bottom,
        Action::NextFile,
        Action::PreviousFile,
        Action::SearchDiffs,
        Action::NextHunk,
        Action::PreviousHunk,
        Action::ToggleViewed,
        Action::ToggleCollapse,
        Action::Refresh,
        Action::Ask,
        Action::SwitchSide,
        Action::Comment,
        Action::DeleteComment,
        Action::SubmitReview,
        Action::SendComments,
        Action::OpenSettings,
        Action::ToggleFocus,
        Action::Help,
        Action::Quit,
    ];

    /// The name used in `keys`, and its default keys and help text.
    fn spec(self) -> (&'static str, &'static [&'static str], &'static str) {
        match self {
            Action::MoveDown => (
                "move_down",
                &["j", "down"],
                "move down, or select the next file",
            ),
            Action::MoveUp => (
                "move_up",
                &["k", "up"],
                "move up, or select the previous file",
            ),
            Action::ScrollLeft => ("scroll_left", &["h", "left"], "scroll the code left"),
            Action::ScrollRight => ("scroll_right", &["l", "right"], "scroll the code right"),
            Action::HalfPageDown => ("half_page_down", &["ctrl+d"], "scroll half a page down"),
            Action::HalfPageUp => ("half_page_up", &["ctrl+u"], "scroll half a page up"),
            Action::PageDown => ("page_down", &["pagedown"], "scroll a page down"),
            Action::PageUp => ("page_up", &["pageup"], "scroll a page up"),
            Action::Top => ("top", &["g", "home"], "jump to the top"),
            Action::Bottom => ("bottom", &["G", "end"], "jump to the bottom"),
            Action::NextFile => ("next_file", &["n"], "next file, or stop in a walkthrough"),
            Action::PreviousFile => (
                "previous_file",
                &["p"],
                "previous file, or stop in a walkthrough",
            ),
            Action::SearchDiffs => ("search_diffs", &["/"], "find text in the diffs"),
            Action::NextHunk => ("next_hunk", &["]"], "next hunk"),
            Action::PreviousHunk => ("previous_hunk", &["["], "previous hunk"),
            Action::ToggleViewed => (
                "toggle_viewed",
                &["v"],
                "mark the selected file or stop as viewed",
            ),
            Action::ToggleCollapse => (
                "toggle_collapse",
                &["z"],
                "collapse or expand the file or card",
            ),
            Action::Refresh => ("refresh", &["r"], "read the changes again"),
            Action::Ask => ("ask", &["a"], "ask the agent about the cursor's line"),
            Action::SwitchSide => ("switch_side", &["s"], "move the cursor to the other side"),
            Action::Comment => ("comment", &["c"], "comment on the cursor's line"),
            Action::DeleteComment => ("delete_comment", &["d"], "delete the draft or answer"),
            Action::SubmitReview => (
                "submit_review",
                &["S"],
                "submit a review of the pull request",
            ),
            Action::SendComments => ("send_comments", &["m"], "send the comments to an agent"),
            Action::OpenSettings => ("open_settings", &[","], "change the settings"),
            Action::ToggleFocus => (
                "toggle_focus",
                &["tab", "shift+tab"],
                "move between files and diff",
            ),
            Action::Help => ("help", &["?"], "show this help"),
            Action::Quit => ("quit", &["q"], "quit"),
        }
    }

    pub fn name(self) -> &'static str {
        self.spec().0
    }

    pub fn description(self) -> &'static str {
        self.spec().2
    }

    pub fn defaults(self) -> Vec<String> {
        self.spec().1.iter().map(|key| (*key).to_owned()).collect()
    }

    /// Its keys as `overrides` lists them, or its defaults. Listing an action replaces all
    /// of its default keys, as in herdr.
    pub fn keys(self, overrides: &HashMap<String, Binding>) -> Vec<String> {
        let keys = match overrides.get(self.name()) {
            None => return self.defaults(),
            Some(Binding::One(key)) => std::slice::from_ref(key),
            Some(Binding::Many(keys)) => keys.as_slice(),
        };
        keys.iter()
            .map(|key| key.trim())
            .filter(|key| !key.is_empty())
            .map(str::to_owned)
            .collect()
    }
}

/// One key or a list of keys. An empty string or list unbinds the action.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum Binding {
    One(String),
    Many(Vec<String>),
}

type Key = (KeyCode, KeyModifiers);

#[derive(Debug, Clone)]
pub struct Keymap {
    actions: HashMap<Key, Action>,
    /// Each action's keys as written, for hints and help.
    labels: HashMap<Action, Vec<String>>,
}

impl Default for Keymap {
    fn default() -> Self {
        Self::new(&HashMap::new()).expect("the default keys are valid")
    }
}

impl Keymap {
    pub fn new(overrides: &HashMap<String, Binding>) -> Result<Self> {
        if let Some(name) = overrides
            .keys()
            .find(|name| Action::ALL.iter().all(|action| action.name() != *name))
        {
            let known: Vec<&str> = Action::ALL.iter().map(|action| action.name()).collect();
            bail!(
                "keys.{name}: unknown action; the actions are {}",
                known.join(", ")
            );
        }
        let labels: HashMap<Action, Vec<String>> = Action::ALL
            .into_iter()
            .map(|action| (action, action.keys(overrides)))
            .collect();

        let mut actions: HashMap<Key, Action> = HashMap::new();
        for action in Action::ALL {
            for label in &labels[&action] {
                let key =
                    parse_key(label).map_err(|error| anyhow!("keys.{}: {error}", action.name()))?;
                if let Some(other) = actions.insert(key, action)
                    && other != action
                {
                    bail!(
                        "keys.{} and keys.{} both use {label:?}",
                        other.name(),
                        action.name()
                    );
                }
            }
        }
        Ok(Self { actions, labels })
    }

    pub fn action(&self, event: KeyEvent) -> Option<Action> {
        self.actions
            .get(&normalize((event.code, event.modifiers)))
            .copied()
    }

    /// The keys of `action` as written, in order. Empty when it is unbound.
    pub fn labels(&self, action: Action) -> &[String] {
        &self.labels[&action]
    }
}

/// How `keys` writes a pressed key, which reads back as the same key, or none for a key
/// rexview can't bind.
pub fn label(event: KeyEvent) -> Option<String> {
    let (code, modifiers) = normalize((event.code, event.modifiers));
    let name = match code {
        KeyCode::Char(' ') => "space".to_owned(),
        KeyCode::Char('+') => "plus".to_owned(),
        KeyCode::Char(character) if modifiers.contains(KeyModifiers::SHIFT) => {
            character.to_ascii_uppercase().to_string()
        }
        KeyCode::Char(character) => character.to_string(),
        KeyCode::BackTab => "shift+tab".to_owned(),
        KeyCode::F(number) => format!("f{number}"),
        code => match code {
            KeyCode::Enter => "enter",
            KeyCode::Esc => "esc",
            KeyCode::Tab => "tab",
            KeyCode::Backspace => "backspace",
            KeyCode::Delete => "delete",
            KeyCode::Left => "left",
            KeyCode::Right => "right",
            KeyCode::Up => "up",
            KeyCode::Down => "down",
            KeyCode::PageUp => "pageup",
            KeyCode::PageDown => "pagedown",
            KeyCode::Home => "home",
            KeyCode::End => "end",
            _ => return None,
        }
        .to_owned(),
    };
    let mut label = String::new();
    for (modifier, written) in [
        (KeyModifiers::CONTROL, "ctrl+"),
        (KeyModifiers::ALT, "alt+"),
        (KeyModifiers::SUPER, "cmd+"),
        (KeyModifiers::HYPER, "hyper+"),
    ] {
        if modifiers.contains(modifier) {
            label.push_str(written);
        }
    }
    // A letter says its Shift with its case, and shift+tab says it in its name.
    if modifiers.contains(KeyModifiers::SHIFT)
        && !matches!(code, KeyCode::Char(_) | KeyCode::BackTab)
    {
        label.push_str("shift+");
    }
    label.push_str(&name);
    Some(label)
}

/// Whether two keys as `keys` writes them are the same key, such as `G` and `shift+g`.
pub fn same_key(one: &str, other: &str) -> bool {
    matches!((parse_key(one), parse_key(other)), (Ok(one), Ok(other)) if one == other)
}

/// Makes a typed key and a configured key compare equal. Terminals report a capital
/// letter with or without Shift, and a symbol such as `?` already includes its Shift.
fn normalize((code, mut modifiers): Key) -> Key {
    match code {
        KeyCode::Char(character) if character.is_ascii_alphabetic() => {
            if character.is_ascii_uppercase() {
                modifiers |= KeyModifiers::SHIFT;
            }
            (KeyCode::Char(character.to_ascii_lowercase()), modifiers)
        }
        KeyCode::Char(_) | KeyCode::BackTab => (code, modifiers - KeyModifiers::SHIFT),
        _ => (code, modifiers),
    }
}

/// Parses a key such as `j`, `G`, `ctrl+d`, `shift+tab`, or `é`.
pub fn parse_key(text: &str) -> Result<Key, String> {
    let text = text.trim();
    if text.starts_with("prefix+") {
        return Err(format!(
            "{text:?} uses a prefix key, which rexview doesn't support"
        ));
    }
    if text.contains("..") {
        return Err(format!(
            "{text:?} is a key range, which rexview doesn't support"
        ));
    }
    let (modifier_text, key_text) = match text.strip_suffix("++") {
        Some(modifiers) => (modifiers, "+"),
        None if text == "+" => ("", "+"),
        None => text.rsplit_once('+').unwrap_or(("", text)),
    };
    let mut modifiers = KeyModifiers::empty();
    let tokens = modifier_text
        .split('+')
        .filter(|_| !modifier_text.is_empty());
    for token in tokens {
        modifiers |= match token.trim().to_lowercase().as_str() {
            "ctrl" | "control" => KeyModifiers::CONTROL,
            "shift" => KeyModifiers::SHIFT,
            "alt" | "option" | "meta" => KeyModifiers::ALT,
            "cmd" | "command" | "super" => KeyModifiers::SUPER,
            "hyper" => KeyModifiers::HYPER,
            _ => return Err(format!("{text:?} has an unknown modifier {token:?}")),
        };
    }

    let mut characters = key_text.chars();
    let single = characters.next().filter(|_| characters.next().is_none());
    let code = match key_text.to_lowercase().as_str() {
        "space" => KeyCode::Char(' '),
        "enter" | "return" => KeyCode::Enter,
        "esc" | "escape" => KeyCode::Esc,
        "tab" if modifiers.contains(KeyModifiers::SHIFT) => KeyCode::BackTab,
        "tab" => KeyCode::Tab,
        "backspace" | "bs" => KeyCode::Backspace,
        "delete" | "del" => KeyCode::Delete,
        "left" => KeyCode::Left,
        "right" => KeyCode::Right,
        "up" => KeyCode::Up,
        "down" => KeyCode::Down,
        "pageup" | "page_up" => KeyCode::PageUp,
        "pagedown" | "page_down" => KeyCode::PageDown,
        "home" => KeyCode::Home,
        "end" => KeyCode::End,
        "minus" => KeyCode::Char('-'),
        "plus" => KeyCode::Char('+'),
        "comma" => KeyCode::Char(','),
        "period" => KeyCode::Char('.'),
        "slash" => KeyCode::Char('/'),
        "backslash" => KeyCode::Char('\\'),
        "quote" => KeyCode::Char('\''),
        "double_quote" | "double-quote" => KeyCode::Char('"'),
        "semicolon" => KeyCode::Char(';'),
        "colon" => KeyCode::Char(':'),
        "percent" => KeyCode::Char('%'),
        "ampersand" => KeyCode::Char('&'),
        "backtick" => KeyCode::Char('`'),
        name if single.is_none() && name.starts_with('f') => match name[1..].parse() {
            Ok(number @ 1..=24) => KeyCode::F(number),
            _ => return Err(format!("{text:?} is not a key")),
        },
        _ => match single {
            Some(character) => KeyCode::Char(character),
            None => return Err(format!("{text:?} is not a key")),
        },
    };
    // Which symbol Shift types depends on the layout, so ask for that symbol instead.
    if let KeyCode::Char(character) = code
        && !character.is_alphabetic()
        && modifiers.contains(KeyModifiers::SHIFT)
    {
        return Err(format!(
            "{text:?} adds Shift to {character:?}; write the character Shift types, such as \"?\" for shift+/"
        ));
    }
    Ok(normalize((code, modifiers)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, modifiers)
    }

    #[test]
    fn descriptions_fit_the_help() {
        for action in Action::ALL {
            assert!(action.description().len() <= 40, "{action:?}");
        }
    }

    #[test]
    fn a_pressed_key_is_written_as_it_reads_back() {
        let pressed = [
            (KeyCode::Char('x'), KeyModifiers::NONE, "x"),
            (KeyCode::Char('G'), KeyModifiers::SHIFT, "G"),
            (KeyCode::Char('d'), KeyModifiers::CONTROL, "ctrl+d"),
            (KeyCode::Char('?'), KeyModifiers::SHIFT, "?"),
            (KeyCode::Char(' '), KeyModifiers::NONE, "space"),
            (KeyCode::Char('+'), KeyModifiers::ALT, "alt+plus"),
            (KeyCode::BackTab, KeyModifiers::SHIFT, "shift+tab"),
            (KeyCode::Down, KeyModifiers::SHIFT, "shift+down"),
            (KeyCode::F(5), KeyModifiers::NONE, "f5"),
        ];
        for (code, modifiers, written) in pressed {
            let event = KeyEvent::new(code, modifiers);
            assert_eq!(label(event).as_deref(), Some(written));
            assert_eq!(parse_key(written), Ok(normalize((code, modifiers))));
        }
        assert_eq!(
            label(KeyEvent::new(KeyCode::CapsLock, KeyModifiers::NONE)),
            None
        );
        assert!(same_key("G", "shift+g"));
        assert!(!same_key("g", "G"));
    }

    #[test]
    fn parses_herdr_style_keys() {
        let none = KeyModifiers::NONE;
        assert_eq!(parse_key("j"), Ok((KeyCode::Char('j'), none)));
        assert_eq!(
            parse_key("G"),
            Ok((KeyCode::Char('g'), KeyModifiers::SHIFT))
        );
        assert_eq!(
            parse_key("shift+g"),
            Ok((KeyCode::Char('g'), KeyModifiers::SHIFT))
        );
        assert_eq!(
            parse_key("ctrl+alt+d"),
            Ok((
                KeyCode::Char('d'),
                KeyModifiers::CONTROL | KeyModifiers::ALT
            ))
        );
        assert_eq!(parse_key("shift+tab"), Ok((KeyCode::BackTab, none)));
        assert_eq!(
            parse_key("ctrl+alt+é"),
            Ok((
                KeyCode::Char('é'),
                KeyModifiers::CONTROL | KeyModifiers::ALT
            ))
        );
        assert_eq!(
            parse_key("ctrl+alt+semicolon"),
            Ok((
                KeyCode::Char(';'),
                KeyModifiers::CONTROL | KeyModifiers::ALT
            ))
        );
        assert_eq!(
            parse_key("ctrl++"),
            Ok((KeyCode::Char('+'), KeyModifiers::CONTROL))
        );
        assert_eq!(parse_key("?"), Ok((KeyCode::Char('?'), none)));
        assert_eq!(parse_key("pagedown"), Ok((KeyCode::PageDown, none)));
        assert_eq!(parse_key("f5"), Ok((KeyCode::F(5), none)));
        assert_eq!(parse_key("f"), Ok((KeyCode::Char('f'), none)));
        for bad in [
            "shift+1",
            "ctrl+shift+/",
            "shift+space",
            "prefix+h",
            "ctrl+alt+shift+1..9",
            "ctrl+",
            "hyperspace",
            "win+d",
            "f99",
        ] {
            assert!(parse_key(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn matches_typed_keys_however_shift_is_reported() {
        let keymap = Keymap::default();
        assert_eq!(
            keymap.action(key(KeyCode::Char('G'), KeyModifiers::NONE)),
            Some(Action::Bottom)
        );
        assert_eq!(
            keymap.action(key(KeyCode::Char('G'), KeyModifiers::SHIFT)),
            Some(Action::Bottom)
        );
        assert_eq!(
            keymap.action(key(KeyCode::Char('?'), KeyModifiers::SHIFT)),
            Some(Action::Help)
        );
        assert_eq!(
            keymap.action(key(KeyCode::BackTab, KeyModifiers::SHIFT)),
            Some(Action::ToggleFocus)
        );
        assert_eq!(
            keymap.action(key(KeyCode::Char('é'), KeyModifiers::NONE)),
            None,
            "a letter of another layout has no key by default"
        );
        assert_eq!(
            keymap.action(key(KeyCode::Char('d'), KeyModifiers::CONTROL)),
            Some(Action::HalfPageDown)
        );
        assert_eq!(
            keymap.action(key(KeyCode::Char('d'), KeyModifiers::NONE)),
            Some(Action::DeleteComment),
            "Ctrl makes another key"
        );
    }

    #[test]
    fn overrides_replace_defaults_and_report_mistakes() {
        let overrides = |entries: &[(&str, Binding)]| -> HashMap<String, Binding> {
            entries
                .iter()
                .map(|(name, binding)| ((*name).to_owned(), binding.clone()))
                .collect()
        };
        let keymap = Keymap::new(&overrides(&[
            ("next_file", Binding::Many(vec!["x".into(), "é".into()])),
            ("switch_side", Binding::One(String::new())),
        ]))
        .unwrap();
        assert_eq!(
            keymap.action(key(KeyCode::Char('x'), KeyModifiers::NONE)),
            Some(Action::NextFile)
        );
        assert_eq!(
            keymap.action(key(KeyCode::Char('n'), KeyModifiers::NONE)),
            None
        );
        assert!(keymap.labels(Action::SwitchSide).is_empty());

        // The cursor keys are rebound like any other, under the names of what they do.
        let keymap =
            Keymap::new(&overrides(&[("move_down", Binding::One("ctrl+n".into()))])).unwrap();
        assert_eq!(
            keymap.action(key(KeyCode::Char('n'), KeyModifiers::CONTROL)),
            Some(Action::MoveDown)
        );
        assert_eq!(
            keymap.action(key(KeyCode::Char('j'), KeyModifiers::NONE)),
            None
        );

        let error =
            |entries: &[(&str, Binding)]| Keymap::new(&overrides(entries)).unwrap_err().to_string();
        assert!(
            error(&[("scroll_down", Binding::One("j".into()))])
                .starts_with("keys.scroll_down: unknown action")
        );
        assert_eq!(
            error(&[("next_file", Binding::One("prefix+n".into()))]),
            "keys.next_file: \"prefix+n\" uses a prefix key, which rexview doesn't support"
        );
        assert_eq!(
            error(&[("next_file", Binding::One("j".into()))]),
            "keys.move_down and keys.next_file both use \"j\""
        );
    }

    #[test]
    fn defaults_use_each_key_once() {
        let keymap = Keymap::default();
        let labels: usize = Action::ALL
            .iter()
            .map(|action| keymap.labels(*action).len())
            .sum();
        assert_eq!(keymap.actions.len(), labels);
    }
}
