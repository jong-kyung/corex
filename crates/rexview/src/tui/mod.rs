//! The terminal UI.

mod app;
pub mod comments;
pub mod highlight;
pub mod keys;
mod markdown;
mod narrative;
mod rows;
mod search;
pub mod store;
pub mod text;
mod tree;
mod view;
pub mod viewed;

use std::io::{Write, stdout};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use crossterm::event::EventStream;
use futures_util::StreamExt;
use ratatui::DefaultTerminal;
use ratatui::buffer::Cell;
use ratatui::crossterm::event::{
    DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture, Event,
    KeyEventKind, KeyboardEnhancementFlags, PopKeyboardEnhancementFlags,
    PushKeyboardEnhancementFlags,
};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{
    self, BeginSynchronizedUpdate, EndSynchronizedUpdate, EnterAlternateScreen,
    LeaveAlternateScreen,
};
use rexview_core::repo::pull_request::{NewComment, send_comment, submit_review};
use rexview_core::repo::{Options, ReviewState, read_state};
use rexview_core::source::Source;
use rexview_core::walkthrough::{self, Walkthrough};
use tokio::sync::{Notify, oneshot};

pub use rows::DiffStyle;

use self::app::App;
use self::comments::{Draft, Drafts};
use crate::agent::{Agent, Progress, Settings};
use crate::ask::Asking;
use crate::config::Config;
use crate::generation::{Generation, Generator, Update};
use crate::viewed_sync::ViewedSync;
use crate::watcher::{FileWatcher, Watcher};

/// Where the review's walkthrough comes from, which decides what a refresh does to it.
pub enum Narrative {
    None,
    /// A walkthrough file, read again for each diff so the author can update it.
    File(PathBuf),
    /// An agent, which writes a walkthrough for each diff.
    Agent(Generator),
}

/// What is under review, as read from where.
pub struct Review {
    pub state: ReviewState,
    pub source: Option<Source>,
    /// Describes the source for the top bar, such as `Local changes`.
    pub label: String,
    /// The Rex block the review was opened from, which takes its comments when an agent
    /// runs there.
    pub from_block: Option<String>,
}

/// Whether a source can change under the review: only local changes can.
pub fn watched(source: Option<&Source>) -> bool {
    matches!(source, None | Some(Source::Branch(_)))
}

/// The settings rexview starts with, and what changes them as it runs.
pub struct Setup {
    pub config: Config,
    /// config.jsonc, which is read again each time it changes.
    pub location: Option<PathBuf>,
    /// The agent, model, and effort the command line gives, over the settings'.
    pub overrides: (Option<Agent>, Option<String>, Option<String>),
    pub settings: Settings,
}

/// How the status bar names the agent, with its model.
fn agent_label(settings: &Settings) -> String {
    match &settings.model {
        Some(model) => format!("{} {model}", settings.agent.name()),
        None => settings.agent.name().to_owned(),
    }
}

/// Woken by whatever the review waits for, once its answer is in, which goes before the
/// wake so the review finds it.
pub static WAKE: Notify = Notify::const_new();

/// Shows the review until the user quits. `watcher` watches the working tree from when
/// the review was read.
pub async fn run(
    review: Review,
    setup: Setup,
    keymap: keys::Keymap,
    narrative: Narrative,
    viewed: viewed::Viewed,
    watcher: Option<Watcher>,
) -> Result<()> {
    let Setup {
        config,
        location,
        overrides,
        settings,
    } = setup;
    let Review {
        state,
        source,
        label,
        from_block,
    } = review;
    let style = config.diff_style;
    // Ask before raw mode starts, so the terminal's answer isn't read as keys.
    let mode = config.theme.mode().unwrap_or_else(highlight::Mode::detect);
    let mut terminal = ratatui::try_init()?;
    // ratatui's panic hook restores the screen but not mouse reporting or pasting.
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = release_input();
        hook(info);
    }));
    let result = match capture_input() {
        Ok(()) => {
            let mut app = App::new(state, label, style, keymap, mode, None, viewed);
            app.can_regenerate = matches!(narrative, Narrative::Agent(_));
            app.comments_prefix = config.review_comments_prefix.clone();
            app.author = author(&app.state.root).await;
            app.in_rex = std::env::var("REX_BLOCK")
                .ok()
                .filter(|own| !own.is_empty())
                .map(|own| app::InRex {
                    own,
                    from: from_block,
                });
            if let Some(pull_request) = &app.state.pull_request {
                let url = pull_request.reference.url();
                app.set_drafts(Drafts::load(Drafts::default_store(), &url));
            }
            app.agent = agent_label(&settings);
            let mut session = Session {
                watcher,
                source,
                options: Options {
                    show_whitespace: config.show_whitespace,
                },
                narrative,
                generation: None,
                settings,
                asking: Vec::new(),
                viewed_sync: ViewedSync::start(),
                sending: None,
                refreshing: None,
                marks_sent: 0,
                linked: Vec::new(),
                upgrade: crate::upgrade::check_in_background(),
                delivering: None,
                settings_watcher: location.clone().map(FileWatcher::start),
                location,
                overrides,
            };
            session.narrate(&mut app, None).await;
            event_loop(&mut terminal, app, session).await
        }
        Err(error) => Err(error.into()),
    };
    let _ = release_input();
    ratatui::restore();
    for failure in result? {
        eprintln!("rexview: {}", text::printable(&failure));
    }
    Ok(())
}

/// What the event loop keeps besides the app: how to read the review again, and the
/// work going on in the background.
struct Session {
    /// The links the last frame made the terminal open.
    linked: Vec<view::ShownLink>,
    source: Option<Source>,
    options: Options,
    narrative: Narrative,
    generation: Option<Generation>,
    watcher: Option<Watcher>,
    /// The agent that answers questions.
    settings: Settings,
    asking: Vec<Asking>,
    viewed_sync: ViewedSync,
    /// What is on its way to GitHub.
    /// The look for a newer rexview, until it answers.
    upgrade: Option<Receiver<String>>,
    delivering: Option<Receiver<(app::Outgoing, Delivered)>>,
    location: Option<PathBuf>,
    settings_watcher: Option<FileWatcher>,
    overrides: (Option<Agent>, Option<String>, Option<String>),
    /// What is on its way to GitHub, with the drafts as they went.
    sending: Option<(app::Send, Vec<Draft>, oneshot::Receiver<Sent>)>,
    /// The review being read again, with how many viewed marks had gone to GitHub when it
    /// started, and the watcher started before the reading.
    refreshing: Option<(u64, oneshot::Receiver<Reread>)>,
    /// How many viewed marks have gone to GitHub.
    marks_sent: u64,
}

/// The review read again, or why it couldn't be.
type Refreshed = Result<ReviewState, String>;

/// A refresh's reading, with the watcher started before it.
type Reread = (Option<Watcher>, Refreshed);

/// GitHub's answer to what was sent.
type Sent = Result<(), String>;

enum Delivered {
    Pasted(String),
    Choose(Vec<crate::rex::AgentTerminal>),
    /// Why they went nowhere, which the comments stay in rexview for.
    Failed(String),
}

impl Delivered {
    fn tell(self, app: &mut App, outgoing: app::Outgoing) {
        match self {
            Delivered::Pasted(agent) => app.sent_comments(&outgoing, &agent),
            Delivered::Choose(agents) => app.choose_agent(outgoing, agents),
            Delivered::Failed(why) => app.notice = Some(why),
        }
    }
}

impl Session {
    /// Takes config.jsonc as it is now. A setting that can't change what is on screen,
    /// such as the diff style it starts with, waits for the next start.
    fn apply_settings(&mut self, app: &mut App) {
        let Some(location) = &self.location else {
            return;
        };
        let read = crate::config::load(location).and_then(|config| {
            let keymap = keys::Keymap::new(&config.keys)?;
            let (agent, model, effort) = self.overrides.clone();
            let settings = config.agent_settings(agent, model, effort, crate::agent::available)?;
            Ok((config, keymap, settings))
        });
        let (config, keymap, settings) = match read {
            Ok(read) => read,
            Err(error) => {
                app.notice = Some(format!("Settings not applied: {error:#}"));
                return;
            }
        };
        app.keymap = keymap;
        app.comments_prefix = config.review_comments_prefix;
        app.agent = agent_label(&settings);
        if let Narrative::Agent(generator) = &mut self.narrative {
            generator.settings = settings.clone();
            generator.custom_prompt = config.walkthrough_prompt;
        }
        self.settings = settings;
        if config.show_whitespace != self.options.show_whitespace {
            self.options.show_whitespace = config.show_whitespace;
            app.refresh = true;
        }
        // shortcut: "auto" keeps the colors in use, since asking the terminal for its
        // background would read its answer as keys; ask before raw mode if that bites.
        if let Some(mode) = config.theme.mode() {
            app.set_mode(mode);
        }
        app.notice = Some("Settings applied.".to_owned());
    }

    /// Pastes the comments in the background, as Rex takes a moment.
    fn deliver(&mut self, app: &mut App) {
        if let Some(delivering) = &self.delivering
            && let Ok((outgoing, delivered)) = delivering.try_recv()
        {
            self.delivering = None;
            app.delivering = false;
            delivered.tell(app, outgoing);
        }
        if self.delivering.is_some() {
            return;
        }
        let (Some(in_rex), Some(outgoing)) = (&app.in_rex, app.to_send.take()) else {
            return;
        };
        let (in_rex, root) = (in_rex.clone(), app.state.root.clone());
        let (sender, receiver) = mpsc::channel();
        self.delivering = Some(receiver);
        app.delivering = true;
        std::thread::spawn(move || {
            let delivered = paste_in_rex(&outgoing, &in_rex, &root);
            let _ = sender.send((outgoing, delivered));
            WAKE.notify_one();
        });
    }

    /// Gives the review on screen its walkthrough. An agent gets the one it replaces.
    /// A walkthrough file is checked even against an empty diff, so the reader learns
    /// where its changes went, which Codiff only says at startup.
    async fn narrate(&mut self, app: &mut App, previous: Option<Walkthrough>) {
        match &self.narrative {
            Narrative::None => {}
            Narrative::File(path) => match read_walkthrough_file(path, &app.state).await {
                Ok(walkthrough) => app.open_walkthrough(walkthrough),
                Err(error) => app.status = Some(app::Status::Failed(format!("{error:#}"))),
            },
            // An agent has nothing to write about an empty diff.
            Narrative::Agent(_) if app.state.files.is_empty() => {}
            Narrative::Agent(generator) => match generator.cached(&app.state) {
                Some(walkthrough) => app.open_walkthrough(walkthrough),
                None => self.generation = Some(generate(app, generator, previous.as_ref())),
            },
        }
    }

    /// Reads a walkthrough file again for the same diff, since its author may have changed
    /// it alone. Codiff leaves that to reloading the window, which rexview doesn't have. A
    /// walkthrough that is the same stays where the reader left it.
    async fn reread_file(&self, app: &mut App) {
        let Narrative::File(path) = &self.narrative else {
            return;
        };
        match read_walkthrough_file(path, &app.state).await {
            Ok(walkthrough) => {
                if matches!(app.status, Some(app::Status::Failed(_))) {
                    app.status = None;
                }
                if app.walkthrough.as_ref() != Some(&walkthrough) {
                    app.open_walkthrough(walkthrough);
                }
            }
            Err(error) => app.status = Some(app::Status::Failed(format!("{error:#}"))),
        }
    }

    /// Takes the viewed marks GitHub has saved, and undoes one it couldn't, returning
    /// why for each, since a later mark that works clears the bottom line's error.
    fn take_saved(&mut self, app: &mut App) -> Vec<String> {
        let mut failed = Vec::new();
        while let Some((saved, restore)) = self.viewed_sync.poll() {
            let change = &saved.change;
            match (saved.result, restore) {
                (Ok(()), _) => app.saved_viewed(&change.path, change.viewed),
                (Err(error), Some(marks)) => {
                    app.restore_viewed(&change.path, &marks, error);
                    failed.extend(app.viewed_error.clone());
                }
                // A later mark of the same file decides what it ends up as.
                (Err(_), None) => {}
            }
        }
        failed
    }

    /// Waits for the comments on their way to an agent's terminal, and returns where they
    /// went, which the screen can't show anymore.
    fn settle_delivery(&mut self, app: &mut App) -> Option<String> {
        let (outgoing, delivered) = self.delivering.take()?.recv().ok()?;
        match delivered {
            Delivered::Choose(_) => {
                app.notice = Some(format!(
                    "rexview quit before an agent was chosen, so {} went nowhere.",
                    outgoing.amount()
                ))
            }
            delivered => delivered.tell(app, outgoing),
        }
        app.notice.take()
    }

    /// Waits for GitHub to answer every viewed mark on its way, takes the answers, and
    /// returns why each that failed did.
    async fn settle_viewed(&mut self, app: &mut App) -> Vec<String> {
        let mut failed = self.take_saved(app);
        while self.viewed_sync.busy() {
            WAKE.notified().await;
            failed.extend(self.take_saved(app));
        }
        failed
    }

    /// Takes GitHub's answer to what was sent, waiting for it when `wait` is set.
    /// Returns why it failed, when it did, which a failure before may have said too.
    async fn take_sent(&mut self, app: &mut App, wait: bool) -> Option<String> {
        let (_, _, sent) = self.sending.as_mut()?;
        let result = match wait {
            true => sent.await.ok(),
            false => match sent.try_recv() {
                Err(oneshot::error::TryRecvError::Empty) => return None,
                answer => answer.ok(),
            },
        };
        let result = result.unwrap_or_else(|| Err("Sending stopped.".to_owned()));
        let (send, drafts, _) = self.sending.take().expect("sending");
        app.sending = false;
        match result {
            Ok(()) => {
                app.sent(send, &drafts);
                None
            }
            Err(error) => {
                app.send_failed(send, error.clone());
                Some(error)
            }
        }
    }

    /// Starts reading the review again while the reviewer goes on, as in Codiff.
    fn start_refresh(&mut self, app: &mut App) {
        let watch = self.watcher.is_some();
        let (root, source, options) = (app.state.root.clone(), self.source.clone(), self.options);
        let (sender, read) = oneshot::channel();
        tokio::spawn(async move {
            // Watching starts before reading, so a change made meanwhile isn't missed.
            let watcher = match watch {
                true => Some(Watcher::start(root.clone()).await),
                false => None,
            };
            let state = read_state(&root, source.as_ref(), options).await;
            let _ = sender.send((watcher, state.map_err(|error| format!("{error:#}"))));
            WAKE.notify_one();
        });
        app.refreshing = true;
        self.refreshing = Some((self.marks_sent, read));
    }

    /// Takes the review read again, if it is in, and shows it when it changed, with a
    /// walkthrough for it.
    async fn take_refreshed(&mut self, app: &mut App) {
        let Some((_, read)) = &mut self.refreshing else {
            return;
        };
        let (watcher, read) = match read.try_recv() {
            Err(oneshot::error::TryRecvError::Empty) => return,
            answer => answer.unwrap_or_else(|_| (None, Err("reading stopped".to_owned()))),
        };
        let (marks_sent, _) = self.refreshing.take().expect("refreshing");
        app.refreshing = false;
        // A mark made meanwhile may be missing from what GitHub said it had viewed, so the
        // reading is dropped for another once the marks are in, as Codiff drops a stale one.
        if marks_sent != self.marks_sent {
            app.refresh = true;
            return;
        }
        let state = match read {
            Ok(state) => state,
            Err(error) => {
                app.refresh_error = Some(format!("Could not refresh: {error}"));
                return;
            }
        };
        self.watcher = watcher;
        // A change the new watcher found while the review was read has woken the loop
        // already, so it shows now.
        app.changed = self.watcher.as_ref().is_some_and(Watcher::changed);
        app.refresh_error = None;
        if state == app.state {
            self.reread_file(app).await;
            return;
        }
        // A walkthrough is about the files, so when they are the same it stays, and so does
        // an agent still writing one, as in Codiff. A new title, description, comment, or
        // viewed mark only shows.
        if state.files == app.state.files {
            let (walkthrough, status) = (app.walkthrough.take(), app.status.take());
            app.reload(state);
            if let Some(walkthrough) = walkthrough {
                app.open_walkthrough(walkthrough);
            }
            app.status = status;
            self.reread_file(app).await;
            return;
        }
        // An agent still writing about the old diff stops.
        let stopped = self.generation.is_some();
        self.generation = None;
        let previous = app.walkthrough.take();
        app.reload(state);
        self.narrate(app, previous).await;
        // The terminal heard the agent start, so it hears that it stopped, unless another
        // took its place.
        if stopped && self.generation.is_none() {
            report("idle", "Walkthrough stopped");
        }
    }
}

/// Runs the review until the reviewer quits, and returns what went wrong with GitHub on
/// the way out, which the terminal shows once it is back.
async fn event_loop(
    terminal: &mut DefaultTerminal,
    mut app: App,
    mut session: Session,
) -> Result<Vec<String>> {
    // What is on its way to GitHub is settled even when the review stops on an error.
    let reviewed = review(terminal, &mut app, &mut session).await;
    // A mark GitHub refuses after the reviewer quit is still undone, so it isn't saved.
    let mut failed = session.settle_viewed(&mut app).await;
    // Drafts GitHub took are cleared before quitting, so they aren't sent again.
    if let Some(error) = session.take_sent(&mut app, true).await {
        failed.push(format!(
            "Could not send to GitHub: {error}. Your drafts are still saved."
        ));
    }
    // A review's own comments are gone once rexview quits, so the reviewer learns whether
    // those on their way got to the agent.
    failed.extend(session.settle_delivery(&mut app));
    if let Some(problem) = app.drafts.retry_save() {
        failed.push(format!(
            "Your drafts couldn't be saved, so check them before sending any again: {problem}"
        ));
    }
    // Quitting stops the agent, which the terminal hears about as an interruption.
    if session.generation.is_some() {
        report("idle", "Walkthrough stopped");
    }
    reviewed.map(|()| failed)
}

/// Shows the review and takes its keys until the reviewer quits.
async fn review(
    terminal: &mut DefaultTerminal,
    app: &mut App,
    session: &mut Session,
) -> Result<()> {
    let mut keys = EventStream::new();
    while !app.quit {
        while let Some(update) = session.generation.as_mut().and_then(Generation::poll) {
            if matches!(update, Update::Done(_)) {
                session.generation = None;
            }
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
        if session.sending.is_none()
            && let Some(send) = app.send.take()
            && let Some(pull_request) = app.state.pull_request.clone()
        {
            let root = app.state.root.clone();
            let ids = match &send {
                app::Send::Comment(id) => std::slice::from_ref(id),
                app::Send::Review { drafts, .. } => drafts.as_slice(),
            };
            let drafts: Vec<Draft> = ids
                .iter()
                .filter_map(|id| app.drafts.get(*id).cloned())
                .collect();
            let comments: Vec<NewComment> = drafts.iter().map(Draft::comment).collect();
            let job = send.clone();
            let (sender, result) = oneshot::channel();
            tokio::spawn(async move {
                let sent = match (&job, comments.first()) {
                    (app::Send::Comment(_), Some(comment)) => {
                        send_comment(&root, &pull_request, comment).await
                    }
                    (app::Send::Comment(_), None) => Ok(()),
                    (app::Send::Review { event, body, .. }, _) => {
                        submit_review(&root, &pull_request, *event, body, &comments).await
                    }
                };
                let _ = sender.send(sent.map_err(|error| format!("{error:#}")));
                WAKE.notify_one();
            });
            app.sending = true;
            session.sending = Some((send, drafts, result));
        }
        session.take_sent(app, false).await;
        // A question replaced or deleted stops its agent, so an answer that just came in
        // for it is dropped with it.
        session.asking.retain(|asking| app.waiting(asking.id()));
        for id in std::mem::take(&mut app.to_ask) {
            if let Some(asked) = app.answers.iter().find(|asked| asked.id == id) {
                session.asking.push(Asking::start(
                    &session.settings,
                    &app.state,
                    session.source.as_ref(),
                    &asked.target,
                    &asked.question,
                    id,
                ));
            }
        }
        session.asking.retain_mut(|asking| match asking.poll() {
            Some((id, answer)) => {
                app.answer(id, answer);
                false
            }
            None => true,
        });
        if std::mem::take(&mut app.open_settings) {
            match &session.location {
                Some(location) => open_settings(terminal, app, location)?,
                None => app.notice = Some("Settings need HOME to be set.".to_owned()),
            }
        }
        if session
            .settings_watcher
            .as_ref()
            .is_some_and(FileWatcher::changed)
        {
            session.apply_settings(app);
        }
        if let Some(id) = app.external_edit.take()
            && let Some(draft) = app.drafts.get(id)
        {
            match edit_externally(terminal, &draft.body) {
                Ok(text) => app.finish_input(app::Purpose::EditDraft(id), text),
                Err(error) => app.notice = Some(format!("Could not edit the draft: {error:#}")),
            }
        }
        if let Some(pull_request) = &app.state.pull_request {
            for change in app.viewed_sync.drain(..) {
                let root = app.state.root.clone();
                session.viewed_sync.send(root, pull_request, change);
                session.marks_sent += 1;
            }
        }
        session.take_saved(app);
        if session.watcher.as_ref().is_some_and(Watcher::changed) {
            app.changed = true;
        }
        // A refresh builds the review anew, which would drop text being written or a choice
        // being made, so it waits for them.
        let typing = app.composer.is_some() || app.chooser.is_some();
        // A reading that is in goes first, so a refresh asked for meanwhile can start now.
        if !typing {
            session.take_refreshed(app).await;
        }
        // GitHub must have the marks the reviewer made before it is asked for them again,
        // and one reading at a time is enough.
        let refreshable =
            app.refresh && !typing && session.refreshing.is_none() && !session.viewed_sync.busy();
        if refreshable {
            app.refresh = false;
            session.start_refresh(app);
        }
        if std::mem::take(&mut app.regenerate)
            && let Narrative::Agent(generator) = &session.narrative
        {
            let previous = app.walkthrough.clone();
            session.generation = Some(generate(app, generator, previous.as_ref()));
        }
        session.deliver(app);
        // Synchronized output shows each frame at once instead of line by line.
        execute!(stdout(), BeginSynchronizedUpdate)?;
        let drawn = terminal.draw(|frame| view::draw(frame, app)).map(|frame| {
            let cells = |link: &view::ShownLink| -> Cells {
                (link.x..link.x.saturating_add(link.width))
                    .filter_map(|x| Some((x, link.y, frame.buffer.cell((x, link.y))?.clone())))
                    .collect()
            };
            let unlinked: Vec<_> = session.linked.iter().flat_map(cells).collect();
            let linked: Vec<_> = app
                .links
                .iter()
                .map(|link| (cells(link), link.to.clone()))
                .collect();
            (unlinked, linked)
        });
        if let Ok((unlinked, linked)) = &drawn {
            hyperlink(terminal.backend_mut(), unlinked, linked)?;
        }
        session.linked = std::mem::take(&mut app.links);
        execute!(stdout(), EndSynchronizedUpdate)?;
        drawn?;
        let startable = !app.to_ask.is_empty()
            || refreshable
            || app.regenerate
            || app.external_edit.is_some()
            || app.open_settings
            || (session.delivering.is_none() && app.to_send.is_some())
            || (session.sending.is_none()
                && app.send.is_some()
                && app.state.pull_request.is_some());
        if startable {
            continue;
        }
        if let Some(upgrade) = &session.upgrade {
            match upgrade.try_recv() {
                // Drawn at once, since nothing else may wake the loop before a key.
                Ok(notice) => {
                    app.upgrade = Some(notice);
                    session.upgrade = None;
                    continue;
                }
                Err(mpsc::TryRecvError::Disconnected) => session.upgrade = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        // An agent's time at work shows in seconds as it passes, so the loop redraws each
        // second then.
        let agent_working = session.generation.is_some() || !session.asking.is_empty();
        tokio::select! {
            key = keys.next() => match key {
                Some(Ok(Event::Key(key))) if key.kind == KeyEventKind::Press => app.handle_key(key),
                Some(Ok(Event::Mouse(mouse))) => app.handle_mouse(mouse),
                Some(Ok(Event::Paste(text))) => app.paste(&text),
                Some(Ok(_)) => {}
                Some(Err(error)) => return Err(error.into()),
                None => app.quit = true,
            },
            () = WAKE.notified() => {}
            () = tokio::time::sleep(Duration::from_secs(1)), if agent_working => {}
        }
    }
    Ok(())
}

/// Pastes the comments into the agent's terminal they go to, or the one Rex finds: the
/// one rexview was opened from, or the only one running in the repository.
fn paste_in_rex(outgoing: &app::Outgoing, in_rex: &app::InRex, root: &Path) -> Delivered {
    let to = match &outgoing.to {
        Some(to) => to.clone(),
        None => match crate::rex::agents(in_rex.from.as_deref(), root, &in_rex.own) {
            Err(error) => {
                return Delivered::Failed(format!("Rex couldn't find the agents: {error}."));
            }
            Ok(mut agents) if agents.len() == 1 => agents.remove(0),
            Ok(agents) if agents.is_empty() => {
                return Delivered::Failed("No agent runs in this repository in Rex.".to_owned());
            }
            Ok(agents) => return Delivered::Choose(agents),
        },
    };
    match crate::rex::send(&to, &outgoing.text) {
        Ok(()) => Delivered::Pasted(to.agent),
        Err(error) => {
            Delivered::Failed(format!("{} couldn't take the comments: {error}.", to.agent))
        }
    }
}

/// Cells of a frame, by where they are.
type Cells = Vec<(u16, u16, Cell)>;

/// Makes the links on screen open when clicked, with OSC 8, by writing their cells again
/// within a link. ratatui only writes cells that change, so the last frame's links are
/// written again without one first, or a cell that kept its letter would keep its link.
/// The cursor goes back where the frame put it.
fn hyperlink(
    out: &mut ratatui::backend::CrosstermBackend<std::io::Stdout>,
    unlinked: &[(u16, u16, Cell)],
    linked: &[(Cells, std::sync::Arc<str>)],
) -> std::io::Result<()> {
    use ratatui::backend::Backend;
    if unlinked.is_empty() && linked.is_empty() {
        return Ok(());
    }
    let draw = |out: &mut ratatui::backend::CrosstermBackend<std::io::Stdout>,
                cells: &[(u16, u16, Cell)]| {
        out.draw(cells.iter().map(|(x, y, cell)| (*x, *y, cell)))
    };
    write!(out, "\x1b7")?;
    draw(out, unlinked)?;
    // A link from a comment goes to the terminal only if nothing in it can end the
    // sequence early.
    for (cells, to) in linked
        .iter()
        .filter(|(_, to)| !to.chars().any(char::is_control))
    {
        write!(out, "\x1b]8;;{to}\x1b\\")?;
        draw(out, cells)?;
        write!(out, "\x1b]8;;\x1b\\")?;
    }
    write!(out, "\x1b8")?;
    Backend::flush(out)
}

/// Codiff's name for who writes comments: git's user name, or else its email.
async fn author(root: &Path) -> String {
    for key in ["user.name", "user.email"] {
        if let Ok(value) = rexview_core::git::git(root, &["config", "--get", key]).await
            && !value.trim().is_empty()
        {
            return value.trim().to_owned();
        }
    }
    app::UNNAMED_AUTHOR.to_owned()
}

/// Reads the walkthrough file at `path` and applies it to `state`, with Codiff's errors:
/// for an empty diff, why the changes it was written for are gone.
pub async fn read_walkthrough_file(path: &Path, state: &ReviewState) -> Result<Walkthrough> {
    let text = std::fs::read_to_string(path).context("Could not read walkthrough file")?;
    let input: serde_json::Value =
        serde_json::from_str(&text).context("Could not read walkthrough file")?;
    let error = match walkthrough::check_hunk_ids(&input, &state.files)
        .and_then(|()| walkthrough::normalize(&input, &state.files))
    {
        Ok(walkthrough) => return Ok(walkthrough),
        Err(error) => error,
    };
    let has_files = !state.files.is_empty();
    match walkthrough::diagnose_mismatch(&state.root, &input, has_files).await {
        Some(diagnosis) => Err(anyhow::anyhow!(diagnosis)),
        None => Err(error.context("Walkthrough file could not be applied to this diff")),
    }
}

/// Asks the terminal for the mouse, for pastes marked so their lines can't act as keys,
/// and for keys told apart where it can, so shift+enter isn't enter, all of which
/// ratatui's restoring leaves on.
fn capture_input() -> std::io::Result<()> {
    execute!(
        stdout(),
        EnableMouseCapture,
        EnableBracketedPaste,
        PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
    )
}

fn release_input() -> std::io::Result<()> {
    execute!(
        stdout(),
        PopKeyboardEnhancementFlags,
        DisableMouseCapture,
        DisableBracketedPaste
    )
}

/// Hands the terminal to `$VISUAL` or `$EDITOR` to edit `text`, and takes it back.
fn edit_externally(screen: &mut DefaultTerminal, text: &str) -> Result<String> {
    let scratch = draft_file(text)?;
    away(screen, || crate::editor::edit(scratch.path()))??;
    Ok(std::fs::read_to_string(scratch.path())?)
}

/// Shows the settings screen, over Rex's window or else in place of the review, which
/// takes what it saves once the file changes.
fn open_settings(terminal: &mut DefaultTerminal, app: &mut App, path: &Path) -> Result<()> {
    let opened = match &app.in_rex {
        Some(_) => crate::rex::open_settings(path),
        None => {
            let program = std::env::current_exe()?;
            match away(terminal, || {
                std::process::Command::new(program)
                    .arg("settings")
                    .arg(path)
                    .status()
            })? {
                Ok(status) if status.success() => Ok(()),
                Ok(status) => Err(anyhow::anyhow!("the settings exited with {status}")),
                Err(error) => Err(error.into()),
            }
        }
    };
    if let Err(error) = opened {
        app.notice = Some(format!("Could not open the settings: {error:#}"));
    }
    Ok(())
}

/// Hands the terminal to `run`, such as an editor, and takes it back. The same terminal
/// goes back to the shell's screen and returns, which keeps it from asking the terminal
/// where its cursor is.
fn away<T>(screen: &mut DefaultTerminal, run: impl FnOnce() -> T) -> Result<T> {
    terminal::disable_raw_mode()?;
    release_input()?;
    execute!(stdout(), LeaveAlternateScreen)?;
    let ran = run();
    terminal::enable_raw_mode()?;
    execute!(
        stdout(),
        EnterAlternateScreen,
        terminal::Clear(terminal::ClearType::All)
    )?;
    capture_input()?;
    // Emptying both buffers makes the next frame draw every cell. Terminal::clear would
    // do it too, but it first asks the terminal for the cursor, which not all answer.
    screen.swap_buffers();
    screen.swap_buffers();
    Ok(ran)
}

/// A file holding `text` for the editor, made under a name nobody can guess or have
/// made first, and removed when dropped.
fn draft_file(text: &str) -> Result<tempfile::NamedTempFile> {
    let mut file = tempfile::Builder::new()
        .prefix("rexview-draft-")
        .suffix(".md")
        .tempfile()?;
    file.write_all(text.as_bytes())?;
    file.flush()?;
    Ok(file)
}

/// Starts an agent on the review, handing it `previous` to update.
fn generate(app: &mut App, generator: &Generator, previous: Option<&Walkthrough>) -> Generation {
    let agent = generator.label();
    report("working", &format!("Writing a walkthrough with {agent}"));
    app.status = Some(app::Status::Generating {
        agent,
        progress: Progress::Waiting,
        started: Instant::now(),
    });
    generator.start(&app.state, previous)
}

/// Tells the terminal what rexview is doing with Rex's program status protocol, OSC 7501,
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
    format!("\x1b]7501;state={state}:app=rexview:msg={message}\x1b\\")
}

#[cfg(test)]
mod tests;
