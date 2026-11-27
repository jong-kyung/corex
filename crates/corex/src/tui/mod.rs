//! The terminal UI.

mod app;
pub mod highlight;
pub mod keys;
mod narrative;
mod rows;
mod text;
mod tree;
mod view;
pub mod viewed;

use std::io::{Write, stdout};
use std::time::{Duration, Instant};

use anyhow::Result;
use corex_core::repo::ReviewState;
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyEventKind,
};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{BeginSynchronizedUpdate, EndSynchronizedUpdate};

pub use rows::DiffStyle;

use self::app::App;
use crate::agent::Progress;
use crate::config::Config;
use crate::generation::{Generation, Generator, Update};

/// Shows the review until the user quits.
pub fn run(
    state: ReviewState,
    label: String,
    config: &Config,
    keymap: keys::Keymap,
    walkthrough: Option<corex_core::walkthrough::Walkthrough>,
    viewed: viewed::Viewed,
    generator: Option<Generator>,
) -> Result<()> {
    let style = config.diff_style;
    // Ask before raw mode starts, so the terminal's answer isn't read as keys.
    let mode = config.theme.mode().unwrap_or_else(highlight::Mode::detect);
    let mut terminal = ratatui::try_init()?;
    // ratatui's panic hook restores the screen but not mouse reporting.
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = execute!(stdout(), DisableMouseCapture);
        hook(info);
    }));
    let result = execute!(stdout(), EnableMouseCapture)
        .map_err(Into::into)
        .and_then(|()| {
            let mut app = App::new(state, label, style, keymap, mode, walkthrough, viewed);
            app.can_regenerate = generator.is_some();
            let cached = generator
                .as_ref()
                .and_then(|generator| generator.cached(&app.state));
            let generation = match (cached, &generator) {
                (Some(walkthrough), _) => {
                    app.open_walkthrough(walkthrough);
                    None
                }
                (None, Some(generator)) => Some(generate(&mut app, generator)),
                (None, None) => None,
            };
            event_loop(&mut terminal, app, generator.as_ref(), generation)
        });
    let _ = execute!(stdout(), DisableMouseCapture);
    ratatui::restore();
    result
}

fn event_loop(
    terminal: &mut DefaultTerminal,
    mut app: App,
    generator: Option<&Generator>,
    mut generation: Option<Generation>,
) -> Result<()> {
    while !app.quit {
        while let Some(update) = generation.as_ref().and_then(Generation::poll) {
            match &update {
                Update::Done(Ok(walkthrough)) => {
                    report("done", &format!("Walkthrough ready: {}", walkthrough.title));
                }
                Update::Done(Err(error)) => {
                    report("error", &format!("Walkthrough failed: {error}"))
                }
                Update::Progress(_) => {}
            }
            app.update(update);
        }
        if std::mem::take(&mut app.regenerate)
            && let Some(generator) = generator
        {
            generation = Some(generate(&mut app, generator));
        }
        // Synchronized output shows each frame at once instead of line by line.
        execute!(stdout(), BeginSynchronizedUpdate)?;
        let drawn = terminal.draw(|frame| view::draw(frame, &mut app));
        execute!(stdout(), EndSynchronizedUpdate)?;
        drawn?;
        // While an agent works, wake up to show its progress and the time passing.
        if app.generating() && !event::poll(Duration::from_millis(250))? {
            continue;
        }
        match event::read()? {
            Event::Key(key) if key.kind == KeyEventKind::Press => app.handle_key(key),
            Event::Mouse(mouse) => app.handle_mouse(mouse),
            _ => {}
        }
    }
    // Quitting stops the agent, which the terminal hears about as an interruption.
    if app.generating() {
        report("idle", "Walkthrough stopped");
    }
    Ok(())
}

/// Starts an agent on the review, handing it the walkthrough on screen to update.
fn generate(app: &mut App, generator: &Generator) -> Generation {
    let agent = generator.label();
    report("working", &format!("Writing a walkthrough with {agent}"));
    app.status = Some(app::Status::Generating {
        agent,
        progress: Progress::Waiting,
        started: Instant::now(),
    });
    generator.start(&app.state, app.walkthrough.as_ref())
}

/// Tells the terminal what corex is doing with Rex's program status protocol, OSC 7501,
/// which other terminals ignore.
fn report(state: &str, message: &str) {
    let _ = stdout().write_all(status_report(state, message).as_bytes());
    let _ = stdout().flush();
}

fn status_report(state: &str, message: &str) -> String {
    use base64::Engine;
    // The message must be one line without control characters, within 2048 bytes.
    let message: String = message
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .take(500)
        .collect();
    let message = base64::engine::general_purpose::STANDARD.encode(message);
    format!("\x1b]7501;state={state}:app=corex:msg={message}\x1b\\")
}

#[cfg(test)]
mod tests;
