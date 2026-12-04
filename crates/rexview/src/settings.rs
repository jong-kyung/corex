use std::collections::HashMap;
use std::io::stdout;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use anyhow::{Context, Result};
use jsonc_parser::cst::CstInputValue;

use ratatui::crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind,
    KeyModifiers, MouseButton, MouseEventKind,
};
use ratatui::crossterm::execute;
use ratatui::layout::Position;
use ratatui::style::Stylize;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::{DefaultTerminal, Frame};

use crate::agent::{self, Agent};
use crate::config::{self, Config, Theme};
use crate::tui::DiffStyle;
use crate::tui::comments::DEFAULT_PREFIX;
use crate::tui::keys::{self, Action, Keymap};
use crate::tui::text::{edit_line, fit, keep_end, width};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Row {
    DiffStyle,
    Whitespace,
    Theme,
    Walkthrough,
    Agent,
    Model,
    Effort,
    Prompt,
    Heading,
    Keys,
}

const ROWS: [Row; 10] = [
    Row::DiffStyle,
    Row::Whitespace,
    Row::Theme,
    Row::Walkthrough,
    Row::Agent,
    Row::Model,
    Row::Effort,
    Row::Prompt,
    Row::Heading,
    Row::Keys,
];

const LABEL_WIDTH: usize = 20;

const SAVE: usize = ROWS.len();
const CANCEL: usize = ROWS.len() + 1;

const BUTTONS: [(&str, usize); 2] = [("[ Save ]", 3), ("[ Cancel ]", 13)];

/// The line of the first setting, under the title and a blank line, and the line of the
/// buttons, under the settings and another.
const FIRST_LINE: usize = 2;
const BUTTONS_LINE: usize = FIRST_LINE + ROWS.len() + 1;

fn amount(changes: usize) -> String {
    match changes {
        1 => "1 change".to_owned(),
        changes => format!("{changes} changes"),
    }
}

impl Row {
    fn label(self) -> &'static str {
        match self {
            Row::DiffStyle => "Diff style",
            Row::Whitespace => "Show whitespace",
            Row::Theme => "Theme",
            Row::Walkthrough => "Walkthrough",
            Row::Agent => "Agent",
            Row::Model => "Model",
            Row::Effort => "Effort",
            Row::Prompt => "Walkthrough prompt",
            Row::Heading => "Comments heading",
            Row::Keys => "Keys",
        }
    }

    fn setting(self) -> &'static str {
        match self {
            Row::DiffStyle => "diff_style",
            Row::Whitespace => "show_whitespace",
            Row::Theme => "theme",
            Row::Walkthrough => "walkthrough",
            Row::Agent => "agent",
            Row::Model => "model",
            Row::Effort => "effort",
            Row::Prompt => "walkthrough_prompt",
            Row::Heading => "review_comments_prefix",
            Row::Keys => "keys",
        }
    }

    fn typed(self) -> bool {
        matches!(self, Row::Model | Row::Prompt | Row::Heading)
    }

    fn value(self, config: &Config) -> Option<Value> {
        match self {
            Row::DiffStyle => (config.diff_style != DiffStyle::default())
                .then(|| Value::Text(config.diff_style.name().to_owned())),
            Row::Whitespace => config.show_whitespace.then_some(Value::Flag(true)),
            Row::Theme => (config.theme != Theme::default())
                .then(|| Value::Text(config.theme.name().to_owned())),
            Row::Walkthrough => (!config.walkthrough()).then_some(Value::Flag(false)),
            Row::Agent => config.agent.and_then(|agent| text(agent.name())),
            Row::Model => config.model.as_deref().and_then(text),
            Row::Effort => config.effort.as_deref().and_then(text),
            Row::Prompt => config.walkthrough_prompt.as_deref().and_then(text),
            Row::Heading => config.review_comments_prefix.as_deref().and_then(text),
            Row::Keys => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Value {
    Text(String),
    Flag(bool),
    Keys(Vec<String>),
}

impl From<Value> for CstInputValue {
    fn from(value: Value) -> Self {
        match value {
            Value::Text(text) => text.into(),
            Value::Flag(flag) => flag.into(),
            Value::Keys(mut keys) if keys.len() == 1 => keys.remove(0).into(),
            Value::Keys(keys) => keys.into(),
        }
    }
}

/// What a change is to: a setting on the screen, or an action's keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Setting {
    Row(Row),
    Keys(Action),
}

impl Setting {
    fn value(self, config: &Config) -> Option<Value> {
        match self {
            Setting::Row(row) => row.value(config),
            Setting::Keys(action) => keys_value(action, action.keys(&config.keys)),
        }
    }
}

/// The most keys the screen gives an action.
const MOST_KEYS: usize = 2;

/// The keys the review takes itself, which no action can have.
const FIXED_KEYS: [(&str, &str); 2] = [
    ("ctrl+c", "quit at once"),
    ("esc", "close a search, the comment box, or a question"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Capture {
    Replace,
    Add,
}

/// A key pressed for one action that another has, waiting for y to move it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Move {
    label: String,
    from: Action,
    capture: Capture,
}

fn text(text: &str) -> Option<Value> {
    Some(Value::Text(text.to_owned()))
}

type Choice = (String, Option<Value>);

#[derive(Debug, Clone, PartialEq, Eq)]
enum Notice {
    Done(String),
    Failed(String),
}

struct Form {
    path: PathBuf,
    /// The settings as the file has them, and with the changes not saved yet.
    saved: Config,
    config: Config,
    edits: Vec<(Setting, Option<Value>)>,
    confirming_discard: bool,
    row: usize,
    /// The list of keys, when it is open, with the action under the cursor.
    keys: Option<usize>,
    capture: Option<Capture>,
    moving: Option<Move>,
    agent_available: bool,
    input: Option<String>,
    models: HashMap<Agent, Vec<String>>,
    fallback: Agent,
    notice: Option<Notice>,
    quit: bool,
    edit_file: bool,
}

pub fn run(path: Option<PathBuf>) -> Result<()> {
    let path = match path {
        Some(path) => path,
        None => config::location().context("no place for config.jsonc; set HOME")?,
    };
    config::write_template(&path)?;
    let mut form = Form::open(path, Agent::first_available(agent::available));
    form.agent_available = Agent::any_available(agent::available);
    let models = list_models();
    let mut terminal = init()?;
    let shown = show(&mut terminal, &mut form, &models);
    restore();
    shown
}

/// The terminal for the screen, which takes clicks too.
fn init() -> Result<DefaultTerminal> {
    let terminal = ratatui::try_init()?;
    execute!(stdout(), EnableMouseCapture)?;
    Ok(terminal)
}

fn restore() {
    let _ = execute!(stdout(), DisableMouseCapture);
    ratatui::restore();
}

fn list_models() -> Receiver<(Agent, Vec<String>)> {
    let (sender, receiver) = mpsc::channel();
    for agent in Agent::PREFERRED
        .into_iter()
        .filter(|&agent| agent::available(agent))
    {
        let sender = sender.clone();
        std::thread::spawn(move || {
            let _ = sender.send((agent, agent::models(agent)));
        });
    }
    receiver
}

fn show(
    terminal: &mut DefaultTerminal,
    form: &mut Form,
    models: &Receiver<(Agent, Vec<String>)>,
) -> Result<()> {
    let mut listing = true;
    let mut changed = true;
    while !form.quit {
        while listing {
            match models.try_recv() {
                Ok((agent, listed)) => {
                    form.models.insert(agent, listed);
                    changed = true;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => listing = false,
            }
        }
        if std::mem::take(&mut changed) {
            terminal.draw(|frame| draw(frame, form))?;
        }
        // Keys are waited for in turns while the models are still being listed.
        if !listing || event::poll(Duration::from_millis(100))? {
            // Moving the mouse changes nothing on screen.
            changed = match event::read()? {
                Event::Key(key) if key.kind == KeyEventKind::Press => {
                    form.press(key);
                    true
                }
                Event::Mouse(mouse) if mouse.kind == MouseEventKind::Down(MouseButton::Left) => {
                    form.click(mouse.column, mouse.row);
                    true
                }
                Event::Resize(..) => true,
                _ => false,
            };
        }
        if std::mem::take(&mut form.edit_file) {
            restore();
            let edited = crate::editor::edit(&form.path);
            *terminal = init()?;
            form.reread(edited);
            changed = true;
        }
    }
    Ok(())
}

impl Form {
    fn open(path: PathBuf, fallback: Agent) -> Self {
        let mut form = Self {
            path,
            saved: Config::default(),
            config: Config::default(),
            edits: Vec::new(),
            confirming_discard: false,
            row: 0,
            keys: None,
            capture: None,
            moving: None,
            agent_available: true,
            input: None,
            models: HashMap::new(),
            fallback,
            notice: None,
            quit: false,
            edit_file: false,
        };
        match config::load(&form.path) {
            Ok(config) => (form.saved, form.config) = (config.clone(), config),
            Err(error) => form.notice = Some(Notice::Failed(format!("{error:#}"))),
        }
        form
    }

    fn reread(&mut self, edited: Result<()>) {
        self.notice = Some(match edited.and_then(|()| config::load(&self.path)) {
            Ok(config) => {
                (self.saved, self.config) = (config.clone(), config);
                self.edits.clear();
                Notice::Done("Read config.jsonc.".to_owned())
            }
            Err(error) => Notice::Failed(format!("{error:#}")),
        });
    }

    fn changed(&self, setting: Setting) -> bool {
        match setting {
            Setting::Row(Row::Keys) => Action::ALL
                .into_iter()
                .any(|action| self.changed(Setting::Keys(action))),
            setting => setting.value(&self.saved) != setting.value(&self.config),
        }
    }

    fn changes(&self) -> usize {
        let rows = ROWS
            .into_iter()
            .filter(|&row| row != Row::Keys)
            .map(Setting::Row);
        let keys = Action::ALL.into_iter().map(Setting::Keys);
        rows.chain(keys)
            .filter(|&setting| self.changed(setting))
            .count()
    }

    fn agent(&self) -> Agent {
        self.config.agent.unwrap_or(self.fallback)
    }

    fn choices(&self, row: Row) -> Vec<Choice> {
        let named = |names: &[&str]| -> Vec<Choice> {
            names
                .iter()
                .map(|name| ((*name).to_owned(), text(name)))
                .collect()
        };
        let with_default = |default: String, rest: Vec<Choice>| {
            std::iter::once((default, None)).chain(rest).collect()
        };
        match row {
            Row::DiffStyle => with_default(
                DiffStyle::Split.name().to_owned(),
                named(&[DiffStyle::Unified.name()]),
            ),
            Row::Whitespace => with_default(
                "off".to_owned(),
                vec![("on".to_owned(), Some(Value::Flag(true)))],
            ),
            Row::Theme => with_default(
                Theme::Auto.name().to_owned(),
                named(&[Theme::Dark.name(), Theme::Light.name()]),
            ),
            Row::Walkthrough => with_default(
                match self.agent_available {
                    true => "on".to_owned(),
                    false => "on · no agent found".to_owned(),
                },
                vec![("off".to_owned(), Some(Value::Flag(false)))],
            ),
            Row::Agent => with_default(
                format!("auto, {}", self.fallback.label()),
                Agent::PREFERRED
                    .iter()
                    .map(|agent| (agent.label().to_owned(), text(agent.name())))
                    .collect(),
            ),
            Row::Model => {
                let agent = self.agent();
                let default = match config::default_model(agent) {
                    Some(model) => format!("default, {model}"),
                    None => format!("{}'s default", agent.label()),
                };
                // A model typed in comes first, then the ones rexview knows and any more the
                // CLI lists.
                let listed = self
                    .models
                    .get(&agent)
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                let mut models: Vec<&str> = agent::known_models(agent).to_vec();
                for model in listed {
                    if !models.contains(&model.as_str()) {
                        models.push(model);
                    }
                }
                if let Some(typed) = self.config.model.as_deref()
                    && !models.contains(&typed)
                {
                    models.insert(0, typed);
                }
                with_default(
                    default,
                    models
                        .into_iter()
                        .map(|model| (model.to_owned(), text(model)))
                        .collect(),
                )
            }
            Row::Effort => with_default("default".to_owned(), named(self.agent().efforts())),
            Row::Prompt | Row::Heading | Row::Keys => Vec::new(),
        }
    }

    fn value(&self, row: Row) -> Option<Value> {
        row.value(&self.config)
    }

    fn press(&mut self, key: KeyEvent) {
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        if self.confirming_discard {
            match key.code {
                KeyCode::Char('y') => self.quit = true,
                KeyCode::Char('n') | KeyCode::Esc => self.confirming_discard = false,
                _ => {}
            }
            return;
        }
        let waiting = self.input.is_some() || self.capture.is_some() || self.moving.is_some();
        if control && key.code == KeyCode::Char('s') && !waiting {
            self.save();
            return;
        }
        if let Some(at) = self.keys {
            self.press_in_keys(Action::ALL[at], key);
            return;
        }
        let Some(&row) = ROWS.get(self.row) else {
            match key.code {
                KeyCode::Enter if self.row == SAVE => self.save(),
                KeyCode::Enter => self.cancel(),
                _ => self.navigate(key),
            }
            return;
        };
        self.press_on(row, key);
    }

    fn navigate(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('j') | KeyCode::Down | KeyCode::Tab => {
                self.row = (self.row + 1).min(CANCEL)
            }
            KeyCode::Char('k') | KeyCode::Up | KeyCode::BackTab => {
                self.row = self.row.saturating_sub(1)
            }
            KeyCode::Char('q') | KeyCode::Esc => self.cancel(),
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => self.quit = true,
            _ => {}
        }
    }

    fn save(&mut self) {
        if self.changes() == 0 {
            self.quit = true;
            return;
        }
        let written = self
            .apply(&self.edits)
            .and_then(|(_, text)| crate::install::write(&self.path, &text));
        match written {
            Ok(()) => self.quit = true,
            Err(error) => self.notice = Some(Notice::Failed(format!("{error:#}"))),
        }
    }

    fn click(&mut self, column: u16, line: u16) {
        // shortcut: the list of keys takes no clicks, since it scrolls; map the click
        // through its scroll if readers reach for the mouse there.
        if self.confirming_discard || self.input.is_some() || self.keys.is_some() {
            return;
        }
        let (column, line) = (usize::from(column), usize::from(line));
        if let Some(row) = line.checked_sub(FIRST_LINE).filter(|row| *row < ROWS.len()) {
            self.row = row;
            return;
        }
        if line != BUTTONS_LINE {
            return;
        }
        for (index, (button, at)) in BUTTONS.iter().enumerate() {
            if (*at..at + width(button)).contains(&column) {
                match SAVE + index {
                    SAVE => self.save(),
                    _ => self.cancel(),
                }
            }
        }
    }

    fn cancel(&mut self) {
        match self.changes() {
            0 => self.quit = true,
            _ => self.confirming_discard = true,
        }
    }

    /// The settings the edits make of the file as it is now, and its text with them, when
    /// rexview takes them.
    fn apply(&self, edits: &[(Setting, Option<Value>)]) -> Result<(Config, String)> {
        let text = crate::install::read(&self.path)?;
        let text = edits.iter().try_fold(text, |text, (setting, value)| {
            let value = value.clone().map(Into::into);
            match setting {
                Setting::Row(row) => config::edit(&text, row.setting(), value),
                Setting::Keys(action) => config::edit_keys(&text, action.name(), value),
            }
        })?;
        let config = config::parse(&text).context("config.jsonc has an error")?;
        config.agent_settings(None, None, None, |agent| agent == self.fallback)?;
        Keymap::new(&config.keys)?;
        Ok((config, text))
    }

    fn press_on(&mut self, row: Row, key: KeyEvent) {
        if let Some(input) = &mut self.input {
            match key.code {
                KeyCode::Enter => {
                    let typed = self.input.take().unwrap_or_default();
                    self.set(row, (!typed.is_empty()).then_some(Value::Text(typed)));
                }
                KeyCode::Esc => self.input = None,
                _ => {
                    edit_line(input, key);
                }
            }
            return;
        }
        match key.code {
            KeyCode::Char('l') | KeyCode::Right => self.step(row, 1),
            KeyCode::Char('h') | KeyCode::Left => self.step(row, -1),
            KeyCode::Enter if row == Row::Keys => {
                self.keys = Some(0);
                self.notice = None;
            }
            KeyCode::Enter if row.typed() => {
                self.input = Some(match self.value(row) {
                    Some(Value::Text(text)) => text,
                    _ => String::new(),
                });
            }
            KeyCode::Enter => self.step(row, 1),
            _ => self.navigate(key),
        }
    }

    fn press_in_keys(&mut self, action: Action, key: KeyEvent) {
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        if let Some(moving) = self.moving.take() {
            if key.code == KeyCode::Char('y') {
                self.bind(action, moving.capture, moving.label, Some(moving.from));
            }
            self.notice = None;
            return;
        }
        if let Some(capture) = self.capture.take() {
            self.notice = None;
            match (key.code, keys::label(key)) {
                (KeyCode::Esc, _) => {}
                (KeyCode::Char('c'), _) if control => {
                    self.notice = Some(Notice::Failed("ctrl+c is fixed.".to_owned()));
                }
                (_, None) => {
                    self.notice = Some(Notice::Failed("rexview can't take that key.".to_owned()));
                }
                (_, Some(label)) => match self.owner(key) {
                    Some(from) if from != action => {
                        self.moving = Some(Move {
                            label,
                            from,
                            capture,
                        })
                    }
                    _ => self.bind(action, capture, label, None),
                },
            }
            return;
        }
        let at = self.keys.unwrap_or_default();
        let held = action.keys(&self.config.keys);
        self.notice = None;
        match key.code {
            KeyCode::Char('j') | KeyCode::Down => {
                self.keys = Some((at + 1).min(Action::ALL.len() - 1))
            }
            KeyCode::Char('k') | KeyCode::Up => self.keys = Some(at.saturating_sub(1)),
            KeyCode::Enter => self.capture = Some(Capture::Replace),
            KeyCode::Char('a') if held.len() >= MOST_KEYS => {
                self.notice = Some(Notice::Failed(format!(
                    "{} has {MOST_KEYS} keys; replace them with ⏎ or remove one with ⌫.",
                    action.name()
                )));
            }
            KeyCode::Char('a') => self.capture = Some(Capture::Add),
            KeyCode::Backspace => {
                let left = held[..held.len().saturating_sub(1)].to_vec();
                self.change(vec![(Setting::Keys(action), keys_value(action, left))]);
            }
            KeyCode::Char('r') => self.change(vec![(Setting::Keys(action), None)]),
            // The editor writes the file itself, which would mix with changes not saved.
            KeyCode::Char('e') if self.changes() > 0 => {
                self.notice = Some(Notice::Failed(
                    "Save or cancel the changes before editing the file.".to_owned(),
                ));
            }
            KeyCode::Char('e') => self.edit_file = true,
            KeyCode::Char('q') | KeyCode::Esc => self.keys = None,
            KeyCode::Char('c') if control => self.quit = true,
            _ => {}
        }
    }

    /// The action that has the key now, if any.
    fn owner(&self, key: KeyEvent) -> Option<Action> {
        Keymap::new(&self.config.keys).ok()?.action(key)
    }

    /// Gives `action` the key `label`, in place of its keys or beside them, and takes it
    /// from the action `from` that has it.
    fn bind(&mut self, action: Action, capture: Capture, label: String, from: Option<Action>) {
        let mut held = match capture {
            Capture::Replace => Vec::new(),
            Capture::Add => action.keys(&self.config.keys),
        };
        if !held.iter().any(|key| keys::same_key(key, &label)) {
            held.push(label.clone());
        }
        let mut change = vec![(Setting::Keys(action), keys_value(action, held))];
        if let Some(from) = from {
            let left = from
                .keys(&self.config.keys)
                .into_iter()
                .filter(|key| !keys::same_key(key, &label))
                .collect();
            change.push((Setting::Keys(from), keys_value(from, left)));
        }
        self.change(change);
    }

    fn step(&mut self, row: Row, by: isize) {
        let choices = self.choices(row);
        if choices.is_empty() {
            return;
        }
        let value = self.value(row);
        let at = choices
            .iter()
            .position(|(_, choice)| *choice == value)
            .unwrap_or(0);
        let next = (at as isize + by).rem_euclid(choices.len() as isize) as usize;
        self.set(row, choices[next].1.clone());
    }

    fn set(&mut self, row: Row, value: Option<Value>) {
        let mut change = vec![(Setting::Row(row), value)];
        if row == Row::Agent {
            change.extend([
                (Setting::Row(Row::Model), None),
                (Setting::Row(Row::Effort), None),
            ]);
        }
        self.change(change);
    }

    fn change(&mut self, change: Vec<(Setting, Option<Value>)>) {
        let mut edits = self.edits.clone();
        for (setting, value) in change {
            edits.retain(|(kept, _)| *kept != setting);
            edits.push((setting, value));
        }
        match self.apply(&edits) {
            Ok((config, _)) => {
                // A setting back as saved has nothing for Save to write over the file.
                edits.retain(|(setting, _)| setting.value(&self.saved) != setting.value(&config));
                self.config = config;
                self.edits = edits;
                self.notice = None;
            }
            Err(error) => self.notice = Some(Notice::Failed(format!("{error:#}"))),
        }
    }

    fn shown(&self, row: Row, choices: &[Choice]) -> String {
        let value = self.value(row);
        if let Some((label, _)) = choices.iter().find(|(_, choice)| *choice == value) {
            return label.clone();
        }
        match (row, value) {
            (Row::Keys, _) => "change the keys".to_owned(),
            (_, Some(Value::Text(text))) => text,
            (Row::Heading, None) => format!("default, {DEFAULT_PREFIX}"),
            _ => "none".to_owned(),
        }
    }
}

/// An action's keys as a change: none when they are its defaults.
fn keys_value(action: Action, keys: Vec<String>) -> Option<Value> {
    (keys != action.defaults()).then_some(Value::Keys(keys))
}

const ACTION_WIDTH: usize = 17;
const KEYS_WIDTH: usize = 18;

fn draw_keys(frame: &mut Frame, form: &Form, at: usize) {
    let area = frame.area();
    let mut lines = vec![
        Line::from(vec![
            " Keys ".bold(),
            Span::raw(form.path.display().to_string()).dim(),
        ]),
        Line::default(),
    ];
    let room = usize::from(area.width).saturating_sub(3 + ACTION_WIDTH + KEYS_WIDTH + 4);
    // The title above and a blank line, a notice, and the hints below.
    let shown = usize::from(area.height).saturating_sub(5).max(1);
    let rows = Action::ALL.len() + FIXED_KEYS.len();
    let first = (at + 1)
        .saturating_sub(shown)
        .min(rows.saturating_sub(shown));
    for index in first..rows.min(first + shown) {
        let line = match Action::ALL.get(index) {
            Some(action) => {
                let selected = index == at;
                let name = format!("{:<ACTION_WIDTH$}", action.name());
                let held = action.keys(&form.config.keys).join(", ");
                let held = format!("{:<KEYS_WIDTH$}", fit(&held, KEYS_WIDTH));
                let mut line = Line::from(vec![
                    Span::raw(if selected { " › " } else { "   " }),
                    if selected { name.bold() } else { name.into() },
                    if selected { held.cyan() } else { held.into() },
                    Span::raw(format!("  {}", fit(action.description(), room).trim_end())).dim(),
                ]);
                if form.changed(Setting::Keys(*action)) {
                    line.push_span(Span::raw(" •").yellow());
                }
                line
            }
            None => {
                let (key, what) = FIXED_KEYS[index - Action::ALL.len()];
                Line::from(format!(
                    "   {:<ACTION_WIDTH$}{:<KEYS_WIDTH$}  {}",
                    "fixed",
                    key,
                    fit(what, room).trim_end()
                ))
                .dim()
            }
        };
        lines.push(line);
    }
    lines.push(Line::default());
    let action = Action::ALL[at].name();
    lines.push(match (&form.moving, form.capture, &form.notice) {
        (Some(moving), _, _) => Line::from(format!(
            " {} is {}'s. Move it to {action}? y/n",
            moving.label,
            moving.from.name()
        ))
        .yellow(),
        (None, Some(_), _) => Line::from(format!(" Press the key for {action}.")).yellow(),
        _ if form.confirming_discard => {
            Line::from(format!(" Discard {}? y/n", amount(form.changes()))).yellow()
        }
        (None, None, Some(Notice::Done(done))) => Line::from(format!(" {done}")).green(),
        (None, None, Some(Notice::Failed(error))) => Line::from(format!(
            " {}",
            fit(error, usize::from(area.width).saturating_sub(2))
        ))
        .red(),
        (None, None, None) => Line::default(),
    });
    let hints = match (&form.moving, form.capture) {
        (Some(_), _) => "y move  n keep",
        (None, Some(_)) => "esc stop",
        (None, None) => {
            "j/k move  ⏎ set  a add  ⌫ remove  r default  e edit file  esc back  ctrl+s save"
        }
    };
    lines.push(Line::from(format!(" {hints}")).dim());
    frame.render_widget(Paragraph::new(lines), area);
}

fn draw(frame: &mut Frame, form: &Form) {
    if let Some(at) = form.keys {
        draw_keys(frame, form, at);
        return;
    }
    let area = frame.area();
    let room = usize::from(area.width).saturating_sub(LABEL_WIDTH + 7);
    let mut lines = vec![
        Line::from(vec![
            " Settings ".bold(),
            Span::raw(form.path.display().to_string()).dim(),
        ]),
        Line::default(),
    ];
    let mut cursor = None;
    for (index, row) in ROWS.iter().enumerate() {
        let selected = index == form.row;
        let changed = form.changed(Setting::Row(*row));
        let label = format!("{:<LABEL_WIDTH$}", row.label());
        let mut line = Line::from(vec![
            Span::raw(if selected { " › " } else { "   " }),
            if selected { label.bold() } else { label.into() },
        ]);
        match (&form.input, selected) {
            (Some(input), true) => {
                let tail = keep_end(input, room.saturating_sub(1));
                cursor = Some(Position::new(
                    (3 + LABEL_WIDTH + 2 + width(&tail)) as u16,
                    lines.len() as u16,
                ));
                line.push_span(Span::raw(format!("  {tail}")).reversed());
            }
            _ => {
                let choices = form.choices(*row);
                let shown = fit(&form.shown(*row, &choices), room);
                let shown = shown.trim_end();
                line.push_span(match (selected, choices.is_empty()) {
                    (true, false) => Span::raw(format!("‹ {shown} ›")).cyan(),
                    (true, true) => Span::raw(format!("  {shown}")).cyan(),
                    (false, _) => Span::raw(format!("  {shown}")),
                });
            }
        }
        if changed {
            line.push_span(Span::raw(" •").yellow());
        }
        lines.push(line);
    }
    lines.push(Line::default());
    let mut buttons = Line::default();
    for (index, (button, at)) in BUTTONS.iter().enumerate() {
        buttons.push_span(Span::raw(" ".repeat(at - buttons.width())));
        let span = Span::raw(*button);
        buttons.push_span(match form.row == SAVE + index {
            true => span.reversed(),
            false => span,
        });
    }
    lines.push(buttons);
    lines.push(Line::default());
    lines.push(match &form.notice {
        _ if form.confirming_discard => {
            Line::from(format!(" Discard {}? y/n", amount(form.changes()))).yellow()
        }
        Some(Notice::Done(done)) => Line::from(format!(" {done}")).green(),
        Some(Notice::Failed(error)) => Line::from(format!(
            " {}",
            fit(error, usize::from(area.width).saturating_sub(2))
        ))
        .red(),
        None => Line::default(),
    });
    let hints = match (&form.input, ROWS.get(form.row)) {
        (Some(_), _) => "⏎ done  esc cancel  empty for the default",
        (None, Some(Row::Walkthrough)) => "j/k move  ←/→ change for the reviews Rex's key opens",
        (None, Some(Row::Model)) => "j/k move  ←/→ change  ⏎ type a model",
        (None, Some(Row::Prompt | Row::Heading)) => "j/k move  ⏎ type",
        (None, Some(Row::Keys)) => "j/k move  ⏎ open",
        (None, Some(_)) => "j/k move  ←/→ change",
        (None, None) => "j/k move  ⏎ press",
    };
    let hints = match form.input {
        Some(_) => hints.to_owned(),
        None => format!("{hints}  ctrl+s save  esc cancel"),
    };
    lines.push(Line::from(format!(" {hints}")).dim());
    frame.render_widget(Paragraph::new(lines), area);
    if let Some(cursor) = cursor {
        frame.set_cursor_position(cursor);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form(text: &str) -> (tempfile::TempDir, Form) {
        let home = tempfile::TempDir::new().unwrap();
        let path = home.path().join("config.jsonc");
        std::fs::write(&path, text).unwrap();
        let form = Form::open(path, Agent::Codex);
        (home, form)
    }

    fn press(form: &mut Form, keys: &str) {
        for key in keys.chars() {
            let (code, modifiers) = match key {
                '⏎' => (KeyCode::Enter, KeyModifiers::NONE),
                '⌫' => (KeyCode::Backspace, KeyModifiers::NONE),
                '⎋' => (KeyCode::Esc, KeyModifiers::NONE),
                '^' => (KeyCode::Char('s'), KeyModifiers::CONTROL),
                key => (KeyCode::Char(key), KeyModifiers::NONE),
            };
            form.press(KeyEvent::new(code, modifiers));
        }
    }

    fn file(form: &Form) -> String {
        std::fs::read_to_string(&form.path).unwrap()
    }

    #[test]
    fn a_choice_goes_into_the_file_beside_the_readers_comments_once_saved() {
        let (_home, mut form) = form(config::TEMPLATE);
        press(&mut form, "jjl");
        assert_eq!(
            file(&form),
            config::TEMPLATE,
            "nothing is written before Save"
        );
        assert_eq!(form.changes(), 1);
        press(&mut form, "^");
        assert!(form.quit);
        assert!(
            file(&form).contains("\"theme\": \"dark\""),
            "{}",
            file(&form)
        );
        assert!(file(&form).contains("// \"theme\": \"auto\","));
        let mut form = Form::open(form.path.clone(), Agent::Codex);
        press(&mut form, "jjh^");
        assert_eq!(file(&form), config::TEMPLATE);
    }

    #[test]
    fn cancel_asks_before_it_drops_changes() {
        let (_home, mut form) = form(config::TEMPLATE);
        press(&mut form, "⎋");
        assert!(form.quit, "nothing to drop");

        let mut form = Form::open(form.path.clone(), Agent::Codex);
        press(&mut form, "jjl⎋");
        assert!(form.confirming_discard && !form.quit);
        press(&mut form, "n");
        assert!(!form.confirming_discard && !form.quit);
        press(&mut form, "⎋y");
        assert!(form.quit);
        assert_eq!(file(&form), config::TEMPLATE);
    }

    #[test]
    fn the_buttons_save_and_cancel_when_clicked_or_pressed() {
        let (_home, mut clicked) = form("{}");
        press(&mut clicked, "jjl");
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(70, 16)).unwrap();
        terminal.draw(|frame| draw(frame, &clicked)).unwrap();
        let screen = terminal.backend().to_string();
        let (line, text) = screen
            .lines()
            .enumerate()
            .find(|(_, line)| line.contains("[ Save ]"))
            .unwrap();
        // Each line of the backend's text starts with a quote.
        let column = text[..text.find("[ Save ]").unwrap()].chars().count() - 1;
        clicked.click(column as u16 + 1, line as u16);
        assert!(clicked.quit && file(&clicked).contains("\"theme\": \"dark\""));

        let (_home, mut form) = form("{}");
        press(&mut form, "jjl");
        press(&mut form, &"j".repeat(ROWS.len()));
        assert_eq!(form.row, CANCEL);
        press(&mut form, "⏎y");
        assert!(form.quit);
        assert_eq!(file(&form), "{}");
    }

    #[test]
    fn what_the_editor_wrote_stays_after_a_change_undone() {
        let (_home, mut form) = form("{}");
        // Dark and then back to auto leaves nothing to save.
        press(&mut form, "jjlh");
        assert_eq!(form.changes(), 0);
        press(&mut form, &"j".repeat(7));
        press(&mut form, "⏎e");
        assert!(form.edit_file);
        form.edit_file = false;
        std::fs::write(&form.path, r#"{"theme": "light"}"#).unwrap();
        form.reread(Ok(()));
        press(&mut form, "^");
        assert!(file(&form).contains("light"), "{}", file(&form));
    }

    #[test]
    fn a_change_undone_leaves_the_setting_as_saved_elsewhere() {
        let (_home, mut form) = form("{}");
        press(&mut form, "jjlh");
        std::fs::write(&form.path, r#"{"theme": "light"}"#).unwrap();
        press(&mut form, "jjjjj⏎x⏎^");
        assert!(file(&form).contains("light"), "{}", file(&form));
    }

    #[test]
    fn walkthroughs_turn_off_and_say_when_no_agent_writes_them() {
        let (_home, mut form) = form("{}");
        form.agent_available = false;
        press(&mut form, "jjj");
        assert_eq!(
            form.shown(Row::Walkthrough, &form.choices(Row::Walkthrough)),
            "on · no agent found"
        );
        press(&mut form, "l^");
        assert_eq!(
            config::parse(&file(&form)).unwrap().walkthrough,
            Some(false)
        );
    }

    #[test]
    fn a_click_while_typing_leaves_the_text_where_it_is_typed() {
        let (_home, mut form) = form("{}");
        press(&mut form, "jjjjjjj⏎x");
        form.click(4, 7);
        press(&mut form, "⏎^");
        let config = config::parse(&file(&form)).unwrap();
        assert_eq!(
            (
                config.walkthrough_prompt.as_deref(),
                config.model.as_deref()
            ),
            (Some("x"), None)
        );
    }

    #[test]
    fn another_agent_drops_the_model_and_effort() {
        let (_home, mut form) = form(r#"{"agent": "codex", "model": "gpt-5.5", "effort": "high"}"#);
        press(&mut form, "jjjjl^");
        let config = config::parse(&file(&form)).unwrap();
        assert_eq!(config.agent, Some(Agent::Claude));
        assert_eq!((config.model, config.effort), (None, None));
    }

    #[test]
    fn a_typed_prompt_goes_in_and_an_empty_one_leaves() {
        let (_home, mut form) = form("{}");
        press(&mut form, "jjjjjjj⏎Write in Korean.⏎^");
        let prompt = |form: &Form| config::parse(&file(form)).unwrap().walkthrough_prompt;
        assert_eq!(prompt(&form), Some("Write in Korean.".into()));
        let mut form = Form::open(form.path.clone(), Agent::Codex);
        press(&mut form, "jjjjjjj⏎");
        press(&mut form, &"⌫".repeat(16));
        press(&mut form, "⏎^");
        assert_eq!(prompt(&form), None);
    }

    #[test]
    fn the_models_are_the_typed_one_the_known_ones_and_the_listed_ones() {
        let (_home, mut form) = form(r#"{"model": "mine"}"#);
        form.models
            .insert(Agent::Codex, vec!["gpt-6.1-terra".into(), "gpt-5.5".into()]);
        let labels: Vec<String> = form
            .choices(Row::Model)
            .into_iter()
            .map(|(label, _)| label)
            .collect();
        let known = agent::known_models(Agent::Codex);
        let expected: Vec<&str> = ["default, gpt-6.1-terra", "mine"]
            .into_iter()
            .chain(known.iter().copied())
            .chain(["gpt-5.5"])
            .collect();
        assert_eq!(labels, expected);
        press(&mut form, "jjjjjh^");
        assert_eq!(config::parse(&file(&form)).unwrap().model, None);
    }

    #[test]
    fn a_link_whose_file_is_gone_gets_the_file_and_stays_a_link() {
        let home = tempfile::TempDir::new().unwrap();
        let path = home.path().join("config.jsonc");
        std::os::unix::fs::symlink("dotfiles.jsonc", &path).unwrap();
        let mut form = Form::open(path.clone(), Agent::Codex);
        press(&mut form, "jjl^");
        assert!(path.is_symlink());
        let written = std::fs::read_to_string(home.path().join("dotfiles.jsonc")).unwrap();
        assert!(written.contains("\"theme\": \"dark\""), "{written}");
    }

    #[test]
    fn a_broken_file_stays_as_the_reader_wrote_it() {
        let broken = r#"{"agnet": "codex"}"#;
        let (_home, mut form) = form(broken);
        assert!(matches!(&form.notice, Some(Notice::Failed(error)) if error.contains("agnet")));
        press(&mut form, "l^");
        assert!(matches!(&form.notice, Some(Notice::Failed(error)) if error.contains("agnet")));
        assert_eq!(file(&form), broken);
    }

    /// Opens the keys with `action` under the cursor.
    fn keys_at(form: &mut Form, action: &str) {
        press(form, &format!("{}⏎", "j".repeat(ROWS.len() - 1)));
        let at = Action::ALL
            .iter()
            .position(|kept| kept.name() == action)
            .unwrap();
        press(form, &"j".repeat(at));
    }

    fn held(form: &Form, action: &str) -> Vec<String> {
        let action = Action::ALL
            .into_iter()
            .find(|kept| kept.name() == action)
            .unwrap();
        action.keys(&config::parse(&file(form)).unwrap().keys)
    }

    #[test]
    fn a_key_pressed_for_an_action_is_saved_as_its_key() {
        let (_home, mut form) = form("{}");
        keys_at(&mut form, "next_file");
        press(&mut form, "⏎x");
        assert!(form.changed(Setting::Row(Row::Keys)));
        assert_eq!(held(&form, "next_file"), ["n"]);
        press(&mut form, "a");
        form.press(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL));
        press(&mut form, "a");
        assert_eq!(form.capture, None, "two keys are the most");
        press(&mut form, "^");
        assert!(form.quit);
        assert_eq!(held(&form, "next_file"), ["x", "ctrl+x"]);
    }

    #[test]
    fn a_key_another_action_has_moves_once_asked() {
        let (_home, mut form) = form("{}");
        keys_at(&mut form, "next_file");
        press(&mut form, "⏎jn");
        assert_eq!(form.changes(), 0);
        press(&mut form, "⏎jy^");
        assert_eq!(held(&form, "next_file"), ["j"]);
        assert_eq!(held(&form, "move_down"), ["down"]);
    }

    #[test]
    fn keys_go_back_to_their_defaults_and_ctrl_c_stays() {
        let (_home, mut form) = form(r#"{"keys": {"quit": ["x", "Q"]}}"#);
        keys_at(&mut form, "quit");
        press(&mut form, "⌫");
        assert_eq!(form.changes(), 1);
        press(&mut form, "r");
        assert_eq!(form.changes(), 1);
        press(&mut form, "⏎");
        form.press(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
        assert_eq!(
            form.notice,
            Some(Notice::Failed("ctrl+c is fixed.".to_owned()))
        );
        press(&mut form, "^");
        assert_eq!(held(&form, "quit"), ["q"]);
        assert!(!file(&form).contains("keys"), "{}", file(&form));
    }

    #[test]
    fn draws_the_keys() {
        let (_home, mut form) = form(r#"{"keys": {"next_file": "x"}}"#);
        form.path = PathBuf::from("/home/me/.config/rexview/config.jsonc");
        keys_at(&mut form, "next_file");
        press(&mut form, "⏎");
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(90, 16)).unwrap();
        terminal.draw(|frame| draw(frame, &form)).unwrap();
        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn draws_every_setting() {
        let (_home, mut form) = form("{}");
        form.path = PathBuf::from("/home/me/.config/rexview/config.jsonc");
        press(&mut form, "jjljjj");
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(70, 17)).unwrap();
        terminal.draw(|frame| draw(frame, &form)).unwrap();
        insta::assert_snapshot!(terminal.backend());
    }
}
