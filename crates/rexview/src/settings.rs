//! `rexview settings`: a screen that changes config.jsonc in place, keeping what the
//! reader wrote there.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use anyhow::{Context, Result};
use jsonc_parser::cst::CstInputValue;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::Position;
use ratatui::style::Stylize;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::{DefaultTerminal, Frame};

use crate::agent::{self, Agent};
use crate::config::{self, Config, Theme};
use crate::tui::DiffStyle;
use crate::tui::text::{edit_line, fit, width};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Row {
    DiffStyle,
    Whitespace,
    Theme,
    Agent,
    Model,
    Effort,
    Prompt,
    Heading,
    Keys,
}

const ROWS: [Row; 9] = [
    Row::DiffStyle,
    Row::Whitespace,
    Row::Theme,
    Row::Agent,
    Row::Model,
    Row::Effort,
    Row::Prompt,
    Row::Heading,
    Row::Keys,
];

/// The width of the labels' column.
const LABEL: usize = 20;

impl Row {
    fn label(self) -> &'static str {
        match self {
            Row::DiffStyle => "Diff style",
            Row::Whitespace => "Show whitespace",
            Row::Theme => "Theme",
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
}

/// What the file gets for a setting.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Value {
    Text(String),
    Flag(bool),
}

impl From<Value> for CstInputValue {
    fn from(value: Value) -> Self {
        match value {
            Value::Text(text) => text.into(),
            Value::Flag(flag) => flag.into(),
        }
    }
}

fn text(text: &str) -> Option<Value> {
    Some(Value::Text(text.to_owned()))
}

/// A value a row can take, as it shows and as the file gets it, with none for the
/// default, which leaves the setting out.
type Choice = (String, Option<Value>);

#[derive(Debug, Clone, PartialEq, Eq)]
enum Notice {
    Done(String),
    Failed(String),
}

struct Form {
    path: PathBuf,
    config: Config,
    row: usize,
    /// The text typed into the row, while it is typed.
    input: Option<String>,
    /// Each agent's models, once its CLI has listed them.
    models: HashMap<Agent, Vec<String>>,
    /// The agent the settings get when they name none.
    installed: Agent,
    notice: Option<Notice>,
    quit: bool,
    edit_file: bool,
}

/// Opens the settings screen on config.jsonc, or the file at `path`, writing the template
/// there first when there is no file.
pub fn run(path: Option<PathBuf>) -> Result<()> {
    let path = match path {
        Some(path) => path,
        None => config::location().context("no place for config.jsonc; set HOME")?,
    };
    config::write_template(&path)?;
    let installed = Config::default().agent_or_installed(agent::available);
    let mut form = Form::open(path, installed);
    let models = list_models();
    let mut terminal = ratatui::try_init()?;
    let shown = show(&mut terminal, &mut form, &models);
    ratatui::restore();
    shown
}

/// Asks each installed agent for its models, which take a moment to list.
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
    while !form.quit {
        while let Ok((agent, listed)) = models.try_recv() {
            form.models.insert(agent, listed);
        }
        terminal.draw(|frame| draw(frame, form))?;
        if event::poll(Duration::from_millis(100))?
            && let Event::Key(key) = event::read()?
            && key.kind == KeyEventKind::Press
        {
            form.press(key);
        }
        if std::mem::take(&mut form.edit_file) {
            ratatui::restore();
            let edited = crate::editor::edit(&form.path);
            *terminal = ratatui::try_init()?;
            form.reread(edited);
        }
    }
    Ok(())
}

impl Form {
    fn open(path: PathBuf, installed: Agent) -> Self {
        let mut form = Self {
            path,
            config: Config::default(),
            row: 0,
            input: None,
            models: HashMap::new(),
            installed,
            notice: None,
            quit: false,
            edit_file: false,
        };
        form.reread(Ok(()));
        form.notice = form
            .notice
            .take()
            .filter(|notice| matches!(notice, Notice::Failed(_)));
        form
    }

    /// Takes the file as it is now, after the reader's editor had it.
    fn reread(&mut self, edited: Result<()>) {
        let read = edited.and_then(|()| config::load(&self.path));
        self.notice = Some(match read {
            Ok(config) => {
                self.config = config;
                Notice::Done("Read config.jsonc.".to_owned())
            }
            Err(error) => Notice::Failed(format!("{error:#}")),
        });
    }

    fn agent(&self) -> Agent {
        self.config
            .agent_or_installed(|agent| agent == self.installed)
    }

    fn choices(&self, row: Row) -> Vec<Choice> {
        let named = |names: &[&str]| -> Vec<Choice> {
            names
                .iter()
                .map(|name| ((*name).to_owned(), text(name)))
                .collect()
        };
        let mut choices = match row {
            Row::DiffStyle => vec![("split".to_owned(), None)],
            Row::Whitespace => vec![
                ("off".to_owned(), None),
                ("on".to_owned(), Some(Value::Flag(true))),
            ],
            Row::Theme => vec![("auto".to_owned(), None)],
            Row::Agent => vec![(format!("auto, {}", self.installed.label()), None)],
            Row::Model => {
                let agent = self.agent();
                let default = match config::default_model(agent) {
                    Some(model) => format!("default, {model}"),
                    None => format!("{}'s default", agent.label()),
                };
                vec![(default, None)]
            }
            Row::Effort => vec![("default".to_owned(), None)],
            Row::Prompt | Row::Heading | Row::Keys => return Vec::new(),
        };
        match row {
            Row::DiffStyle => choices.extend(named(&["unified"])),
            Row::Theme => choices.extend(named(&["dark", "light"])),
            Row::Agent => choices.extend(
                Agent::PREFERRED
                    .iter()
                    .map(|agent| (agent.label().to_owned(), text(agent.name()))),
            ),
            Row::Model => {
                let listed = self.models.get(&self.agent()).cloned().unwrap_or_default();
                // A model the reader typed stays among them.
                if let Some(model) = &self.config.model
                    && !listed.contains(model)
                {
                    choices.push((model.clone(), text(model)));
                }
                choices.extend(listed.iter().map(|model| (model.clone(), text(model))));
            }
            Row::Effort => choices.extend(named(self.agent().efforts())),
            _ => {}
        }
        choices
    }

    /// The row's value in the settings, as its choices give it.
    fn value(&self, row: Row) -> Option<Value> {
        let config = &self.config;
        match row {
            Row::DiffStyle => match config.diff_style {
                DiffStyle::Split => None,
                DiffStyle::Unified => text("unified"),
            },
            Row::Whitespace => config.show_whitespace.then_some(Value::Flag(true)),
            Row::Theme => match config.theme {
                Theme::Auto => None,
                Theme::Dark => text("dark"),
                Theme::Light => text("light"),
            },
            Row::Agent => config.agent.and_then(|agent| text(agent.name())),
            Row::Model => config.model.as_deref().and_then(text),
            Row::Effort => config.effort.as_deref().and_then(text),
            Row::Prompt => config.walkthrough_prompt.as_deref().and_then(text),
            Row::Heading => config.review_comments_prefix.as_deref().and_then(text),
            Row::Keys => None,
        }
    }

    fn press(&mut self, key: KeyEvent) {
        let row = ROWS[self.row];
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
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            self.quit = true;
            return;
        }
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => self.quit = true,
            KeyCode::Char('j') | KeyCode::Down => self.row = (self.row + 1).min(ROWS.len() - 1),
            KeyCode::Char('k') | KeyCode::Up => self.row = self.row.saturating_sub(1),
            KeyCode::Char('l') | KeyCode::Right => self.step(row, 1),
            KeyCode::Char('h') | KeyCode::Left => self.step(row, -1),
            KeyCode::Enter if row == Row::Keys => self.edit_file = true,
            KeyCode::Enter if row.typed() => {
                self.input = Some(match self.value(row) {
                    Some(Value::Text(text)) => text,
                    _ => String::new(),
                });
            }
            KeyCode::Enter => self.step(row, 1),
            _ => {}
        }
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
        let mut edits = vec![(row.setting(), value)];
        // A model and an effort are their agent's.
        if row == Row::Agent {
            edits.extend([("model", None), ("effort", None)]);
        }
        self.notice = Some(match self.write(edits) {
            Ok(config) => {
                self.config = config;
                Notice::Done("Saved.".to_owned())
            }
            Err(error) => Notice::Failed(format!("{error:#}")),
        });
    }

    /// Writes the edits into the file as it is now, when the settings they make are ones
    /// rexview takes.
    fn write(&self, edits: Vec<(&str, Option<Value>)>) -> Result<Config> {
        let text = match std::fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("could not read {}", self.path.display()));
            }
        };
        let text = edits.into_iter().try_fold(text, |text, (setting, value)| {
            config::edit(&text, setting, value.map(Into::into))
        })?;
        let config = config::parse(&text).context("config.jsonc has an error")?;
        config.agent_settings(None, None, None, |agent| agent == self.installed)?;
        crate::install::write(&self.path, &text)?;
        Ok(config)
    }

    fn shown(&self, row: Row) -> String {
        let choices = self.choices(row);
        let value = self.value(row);
        if let Some((label, _)) = choices.iter().find(|(_, choice)| *choice == value) {
            return label.clone();
        }
        match (row, value) {
            (Row::Keys, _) => "edit config.jsonc".to_owned(),
            (_, Some(Value::Text(text))) => text,
            (Row::Heading, None) => "default, # Address these Review Comments".to_owned(),
            _ => "none".to_owned(),
        }
    }
}

fn draw(frame: &mut Frame, form: &Form) {
    let area = frame.area();
    let room = usize::from(area.width).saturating_sub(LABEL + 7);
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
        let label = format!("{:<LABEL$}", row.label());
        let mut line = Line::from(vec![
            Span::raw(if selected { " › " } else { "   " }),
            if selected { label.bold() } else { label.into() },
        ]);
        match (&form.input, selected) {
            (Some(input), true) => {
                let tail: String = fit_tail(input, room);
                cursor = Some(Position::new(
                    (3 + LABEL + 2 + width(&tail)) as u16,
                    lines.len() as u16,
                ));
                line.push_span(Span::raw(format!("  {tail}")).reversed());
            }
            _ => {
                let shown = fit(&form.shown(*row), room);
                let shown = shown.trim_end();
                let choosable = !form.choices(*row).is_empty();
                line.push_span(match (selected, choosable) {
                    (true, true) => Span::raw(format!("‹ {shown} ›")).cyan(),
                    (true, false) => Span::raw(format!("  {shown}")).cyan(),
                    (false, _) => Span::raw(format!("  {shown}")),
                });
            }
        }
        lines.push(line);
    }
    lines.push(Line::default());
    lines.push(match &form.notice {
        Some(Notice::Done(done)) => Line::from(format!(" {done}")).green(),
        Some(Notice::Failed(error)) => Line::from(format!(
            " {}",
            fit(error, usize::from(area.width).saturating_sub(2))
        ))
        .red(),
        None => Line::default(),
    });
    let row = ROWS[form.row];
    let hints = match (&form.input, row) {
        (Some(_), _) => "⏎ save  esc cancel  empty for the default",
        (None, Row::Model) => "j/k move  ←/→ change  ⏎ type a model  esc close",
        (None, Row::Prompt | Row::Heading) => "j/k move  ⏎ type  esc close",
        (None, Row::Keys) => "j/k move  ⏎ edit config.jsonc  esc close",
        (None, _) => "j/k move  ←/→ change  esc close",
    };
    lines.push(Line::from(format!(" {hints}")).dim());
    frame.render_widget(Paragraph::new(lines), area);
    if let Some(cursor) = cursor {
        frame.set_cursor_position(cursor);
    }
}

/// The end of `text` that fits in `cells`, so the end being typed stays in view.
fn fit_tail(text: &str, cells: usize) -> String {
    let mut tail: Vec<char> = Vec::new();
    let mut used = 0;
    for character in text.chars().rev() {
        let cells_of = width(&character.to_string());
        if used + cells_of > cells.saturating_sub(1) {
            break;
        }
        used += cells_of;
        tail.push(character);
    }
    tail.into_iter().rev().collect()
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
            let code = match key {
                '⏎' => KeyCode::Enter,
                '⌫' => KeyCode::Backspace,
                key => KeyCode::Char(key),
            };
            form.press(KeyEvent::new(code, KeyModifiers::NONE));
        }
    }

    fn file(form: &Form) -> String {
        std::fs::read_to_string(&form.path).unwrap()
    }

    #[test]
    fn a_choice_goes_into_the_file_beside_the_readers_comments() {
        let (_home, mut form) = form(config::TEMPLATE);
        press(&mut form, "jjl");
        assert!(
            file(&form).contains("\"theme\": \"dark\""),
            "{}",
            file(&form)
        );
        assert!(file(&form).contains("// \"theme\": \"auto\","));
        assert_eq!(form.notice, Some(Notice::Done("Saved.".into())));
        // Back at the default, the setting leaves the file.
        press(&mut form, "h");
        assert_eq!(file(&form), config::TEMPLATE);
    }

    #[test]
    fn another_agent_drops_the_model_and_effort() {
        let (_home, mut form) = form(r#"{"agent": "codex", "model": "gpt-5.5", "effort": "high"}"#);
        press(&mut form, "jjjl");
        let config = config::parse(&file(&form)).unwrap();
        assert_eq!(config.agent, Some(Agent::Claude));
        assert_eq!((config.model, config.effort), (None, None));
    }

    #[test]
    fn a_typed_prompt_goes_in_and_an_empty_one_leaves() {
        let (_home, mut form) = form("{}");
        press(&mut form, "jjjjjj⏎Write in Korean.⏎");
        let prompt = |form: &Form| config::parse(&file(form)).unwrap().walkthrough_prompt;
        assert_eq!(prompt(&form), Some("Write in Korean.".into()));
        press(&mut form, "⏎");
        press(&mut form, &"⌫".repeat(16));
        press(&mut form, "⏎");
        assert_eq!(prompt(&form), None);
    }

    #[test]
    fn the_models_are_the_typed_one_and_the_listed_ones() {
        let (_home, mut form) = form(r#"{"model": "mine"}"#);
        form.models.insert(Agent::Codex, vec!["gpt-5.5".into()]);
        let labels: Vec<String> = form
            .choices(Row::Model)
            .into_iter()
            .map(|(label, _)| label)
            .collect();
        assert_eq!(labels, ["default, gpt-6.1-terra", "mine", "gpt-5.5"]);
        press(&mut form, "jjjjl");
        assert_eq!(
            config::parse(&file(&form)).unwrap().model,
            Some("gpt-5.5".into())
        );
    }

    #[test]
    fn a_broken_file_stays_as_the_reader_wrote_it() {
        let broken = r#"{"agnet": "codex"}"#;
        let (_home, mut form) = form(broken);
        assert!(matches!(&form.notice, Some(Notice::Failed(error)) if error.contains("agnet")));
        press(&mut form, "l");
        assert!(matches!(&form.notice, Some(Notice::Failed(error)) if error.contains("agnet")));
        assert_eq!(file(&form), broken);
    }

    #[test]
    fn draws_every_setting() {
        let (_home, mut form) = form("{}");
        form.path = PathBuf::from("/home/me/.config/rexview/config.jsonc");
        press(&mut form, "jjjj");
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(70, 14)).unwrap();
        terminal.draw(|frame| draw(frame, &form)).unwrap();
        insta::assert_snapshot!(terminal.backend());
    }
}
