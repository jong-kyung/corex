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

use std::io::stdout;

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

/// Shows the review until the user quits.
pub fn run(
    state: ReviewState,
    label: String,
    style: DiffStyle,
    keymap: keys::Keymap,
    walkthrough: Option<corex_core::walkthrough::Walkthrough>,
    viewed: viewed::Viewed,
    mode: Option<highlight::Mode>,
) -> Result<()> {
    // Ask before raw mode starts, so the terminal's answer isn't read as keys.
    let mode = mode.unwrap_or_else(highlight::Mode::detect);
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
            event_loop(
                &mut terminal,
                App::new(state, label, style, keymap, mode, walkthrough, viewed),
            )
        });
    let _ = execute!(stdout(), DisableMouseCapture);
    ratatui::restore();
    result
}

fn event_loop(terminal: &mut DefaultTerminal, mut app: App) -> Result<()> {
    while !app.quit {
        // Synchronized output shows each frame at once instead of line by line.
        execute!(stdout(), BeginSynchronizedUpdate)?;
        let drawn = terminal.draw(|frame| view::draw(frame, &mut app));
        execute!(stdout(), EndSynchronizedUpdate)?;
        drawn?;
        match event::read()? {
            Event::Key(key) if key.kind == KeyEventKind::Press => app.handle_key(key),
            Event::Mouse(mouse) => app.handle_mouse(mouse),
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
