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
    NextHunk,
    PreviousHunk,
    NextChapter,
    PreviousChapter,
    ToggleView,
    ToggleViewed,
    Regenerate,
    Refresh,
    Ask,
    ShowAnswer,
    SwitchSide,
    Comment,
    EditComment,
    EditCommentExternally,
    DeleteComment,
    SelectRange,
    SendComment,
    SubmitReview,
    ToggleDiffStyle,
    ToggleFocus,
    Select,
    Help,
    Quit,
}

impl Action {
    pub const ALL: [Action; 35] = [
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
        Action::NextHunk,
        Action::PreviousHunk,
        Action::NextChapter,
        Action::PreviousChapter,
        Action::ToggleView,
        Action::ToggleViewed,
        Action::Regenerate,
        Action::Refresh,
        Action::Ask,
        Action::ShowAnswer,
        Action::SwitchSide,
        Action::Comment,
        Action::EditComment,
        Action::EditCommentExternally,
        Action::DeleteComment,
        Action::SelectRange,
        Action::SendComment,
        Action::SubmitReview,
        Action::ToggleDiffStyle,
        Action::ToggleFocus,
        Action::Select,
        Action::Help,
        Action::Quit,
    ];

    /// The name used in `[keys]`, and its default keys and help text.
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
            Action::NextFile => ("next_file", &["n"], "next file or walkthrough stop"),
            Action::PreviousFile => ("previous_file", &["p"], "previous file or walkthrough stop"),
            Action::NextHunk => ("next_hunk", &["]"], "next hunk"),
            Action::PreviousHunk => ("previous_hunk", &["["], "previous hunk"),
            Action::NextChapter => ("next_chapter", &["}"], "next walkthrough chapter"),
            Action::PreviousChapter => ("previous_chapter", &["{"], "previous walkthrough chapter"),
            Action::ToggleView => ("toggle_view", &["w"], "switch walkthrough and file tree"),
            Action::ToggleViewed => (
                "toggle_viewed",
                &["v"],
                "mark the selected file or stop as viewed",
            ),
            Action::Regenerate => ("regenerate", &["R"], "write the walkthrough again"),
            Action::Refresh => ("refresh", &["r"], "read the changes again"),
            Action::Ask => ("ask", &["a"], "ask the agent about the cursor's line"),
            Action::ShowAnswer => ("show_answer", &["A"], "show the last answer again"),
            Action::SwitchSide => ("switch_side", &["o"], "move the cursor to the other side"),
            Action::Comment => ("comment", &["c"], "comment on the cursor's line"),
            Action::EditComment => ("edit_comment", &["e"], "edit the draft under the cursor"),
            Action::EditCommentExternally => (
                "edit_comment_externally",
                &["E"],
                "edit the draft in $EDITOR",
            ),
            Action::DeleteComment => (
                "delete_comment",
                &["d"],
                "delete the draft under the cursor",
            ),
            Action::SelectRange => ("select_range", &["V"], "select lines to comment on"),
            Action::SendComment => ("send_comment", &["P"], "send the draft as a comment now"),
            Action::SubmitReview => (
                "submit_review",
                &["S"],
                "submit a review of the pull request",
            ),
            Action::ToggleDiffStyle => ("toggle_diff_style", &["s"], "switch split and unified"),
            Action::ToggleFocus => (
                "toggle_focus",
                &["tab", "shift+tab"],
                "move between files and diff",
            ),
            Action::Select => ("select", &["enter"], "show the selected file"),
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
    /// Builds the keymap from `[keys]` overrides. Listing an action replaces all of
    /// its default keys, as in herdr.
    pub fn new(overrides: &HashMap<String, Binding>) -> Result<Self> {
        let mut labels: HashMap<Action, Vec<String>> = Action::ALL
            .iter()
            .map(|action| {
                (
                    *action,
                    action
                        .spec()
                        .1
                        .iter()
                        .map(|key| (*key).to_owned())
                        .collect(),
                )
            })
            .collect();
        for (name, binding) in overrides {
            let action = Action::ALL
                .into_iter()
                .find(|action| action.name() == name)
                .ok_or_else(|| {
                    let known: Vec<&str> = Action::ALL.iter().map(|action| action.name()).collect();
                    anyhow!(
                        "keys.{name}: unknown action; the actions are {}",
                        known.join(", ")
                    )
                })?;
            let keys = match binding {
                Binding::One(key) => vec![key.clone()],
                Binding::Many(keys) => keys.clone(),
            };
            let keys = keys
                .iter()
                .map(|key| key.trim())
                .filter(|key| !key.is_empty());
            labels.insert(action, keys.map(str::to_owned).collect());
        }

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

/// The keys of the Korean two-set layout and the letters at their places, where a
/// doubled consonant, ㅒ, and ㅖ take Shift.
const KOREAN: &str = "ㅂqㅈwㄷeㄱrㅅtㅛyㅕuㅑiㅐoㅔpㅁaㄴsㅇdㄹfㅎgㅗhㅓjㅏkㅣlㅋzㅌxㅊcㅍvㅠbㅜnㅡmㅃQㅉWㄸEㄲRㅆTㅒOㅖP";

/// The key at the same place on a US layout, for a key typed with the Korean input
/// method on, which the terminal reports as its letter: ㅓ is `j`, ㄲ is `R`, and ㅓ
/// with Shift is `J`. Other keys stay as they are.
pub fn from_korean(mut key: KeyEvent) -> KeyEvent {
    let KeyCode::Char(typed) = key.code else {
        return key;
    };
    let mut letters = KOREAN.chars();
    while let (Some(korean), Some(letter)) = (letters.next(), letters.next()) {
        if korean == typed {
            key.code = KeyCode::Char(match key.modifiers.contains(KeyModifiers::SHIFT) {
                true => letter.to_ascii_uppercase(),
                false => letter,
            });
            break;
        }
    }
    key
}

/// Parses a key such as `j`, `G`, `ctrl+d`, `shift+tab`, or `ㅓ`.
pub fn parse_key(text: &str) -> Result<Key, String> {
    let text = text.trim();
    if text.starts_with("prefix+") {
        return Err(format!(
            "{text:?} uses a prefix key, which corex doesn't support"
        ));
    }
    if text.contains("..") {
        return Err(format!(
            "{text:?} is a key range, which corex doesn't support"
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
            parse_key("ctrl+alt+ㅇ"),
            Ok((
                KeyCode::Char('ㅇ'),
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
            keymap.action(key(KeyCode::Char('ㅓ'), KeyModifiers::NONE)),
            None,
            "Korean input is left to the Rex integration"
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
            ("next_file", Binding::Many(vec!["x".into(), "ㅌ".into()])),
            ("toggle_diff_style", Binding::One(String::new())),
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
        assert!(keymap.labels(Action::ToggleDiffStyle).is_empty());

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
            "keys.next_file: \"prefix+n\" uses a prefix key, which corex doesn't support"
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

    #[test]
    fn korean_keys_are_the_letters_at_their_places() {
        let typed = |character: char, modifiers: KeyModifiers| {
            from_korean(KeyEvent::new(KeyCode::Char(character), modifiers)).code
        };
        let none = KeyModifiers::NONE;
        assert_eq!(typed('ㅓ', none), KeyCode::Char('j'));
        assert_eq!(typed('ㅡ', none), KeyCode::Char('m'));
        assert_eq!(typed('ㅓ', KeyModifiers::SHIFT), KeyCode::Char('J'));
        assert_eq!(typed('ㄲ', none), KeyCode::Char('R'));
        assert_eq!(typed('ㅖ', none), KeyCode::Char('P'));
        assert_eq!(typed('ㅊ', KeyModifiers::CONTROL), KeyCode::Char('c'));
        assert_eq!(typed('?', none), KeyCode::Char('?'));
        assert_eq!(typed('가', none), KeyCode::Char('가'));
        // Every letter of the layout has its place.
        let places: String = KOREAN.chars().skip(1).step_by(2).collect();
        assert_eq!(places, "qwertyuiopasdfghjklzxcvbnmQWERTOP");
    }
}
