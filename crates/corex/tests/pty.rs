//! End-to-end tests that run the corex binary in a pseudo-terminal and read its screen
//! through a terminal emulator.

#[path = "../../corex-core/tests/support/mod.rs"]
mod support;

use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use portable_pty::{Child, CommandBuilder, ExitStatus, MasterPty, PtySize, native_pty_system};
use support::{Repo, lines, replace_line};
use tempfile::TempDir;

const ROWS: u16 = 24;
const COLS: u16 = 100;
const TIMEOUT: Duration = Duration::from_secs(10);

/// The device attributes query, which corex sends while asking for the terminal colors.
/// Answering it at once tells corex that colors can't be queried, so it doesn't wait.
const DEVICE_ATTRIBUTES_QUERY: &[u8] = b"\x1b[c";

/// corex ends every frame with this synchronized-update marker, so a screen read right
/// after it is a whole frame rather than one cut off between two reads.
const FRAME_END: &[u8] = b"\x1b[?2026l";

struct Session {
    screen: Arc<Mutex<vt100::Parser>>,
    /// The screen as of the last complete frame.
    frame: Arc<Mutex<Option<String>>>,
    output: Arc<Mutex<Vec<u8>>>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    child: Box<dyn Child + Send + Sync>,
    _master: Box<dyn MasterPty + Send>,
    _config_home: TempDir,
}

impl Session {
    /// Starts corex in `repo` with its own config and state homes, so the user's config
    /// can't leak in and viewed marks can't leak out.
    fn start(repo: &Repo, args: &[&str], config: Option<&str>) -> Self {
        Self::start_with_state(repo, args, config, &TempDir::new().unwrap())
    }

    fn start_with_state(
        repo: &Repo,
        args: &[&str],
        config: Option<&str>,
        state_home: &TempDir,
    ) -> Self {
        let config_home = TempDir::new().unwrap();
        if let Some(config) = config {
            std::fs::create_dir(config_home.path().join("corex")).unwrap();
            std::fs::write(config_home.path().join("corex/config.toml"), config).unwrap();
        }
        let size = PtySize {
            rows: ROWS,
            cols: COLS,
            pixel_width: 0,
            pixel_height: 0,
        };
        let pair = native_pty_system().openpty(size).unwrap();
        let mut command = CommandBuilder::new(env!("CARGO_BIN_EXE_corex"));
        command.args(args);
        command.cwd(repo.path());
        command.env("TERM", "xterm-256color");
        command.env("XDG_CONFIG_HOME", config_home.path());
        command.env("XDG_STATE_HOME", state_home.path());
        let child = pair.slave.spawn_command(command).unwrap();
        drop(pair.slave);

        let screen = Arc::new(Mutex::new(vt100::Parser::new(
            ROWS.try_into().unwrap(),
            COLS.try_into().unwrap(),
            0,
        )));
        let frame = Arc::new(Mutex::new(None));
        let output = Arc::new(Mutex::new(Vec::new()));
        let writer = Arc::new(Mutex::new(pair.master.take_writer().unwrap()));
        let mut reader = pair.master.try_clone_reader().unwrap();
        let (thread_screen, thread_frame, thread_output, thread_writer) = (
            screen.clone(),
            frame.clone(),
            output.clone(),
            writer.clone(),
        );
        std::thread::spawn(move || {
            let mut buffer = [0; 4096];
            let mut answered = 0;
            // The end of the previous read, in case a frame marker spans two reads.
            let mut tail: Vec<u8> = Vec::new();
            while let Ok(read) = reader.read(&mut buffer) {
                if read == 0 {
                    break;
                }
                let chunk = &buffer[..read];
                let joined = [tail.as_slice(), chunk].concat();
                let mut processed = 0;
                for end in (FRAME_END.len()..=joined.len())
                    .filter(|&end| &joined[end - FRAME_END.len()..end] == FRAME_END)
                {
                    let cut = end - tail.len();
                    let mut parser = thread_screen.lock().unwrap();
                    parser.process(&chunk[processed..cut]);
                    *thread_frame.lock().unwrap() = Some(parser.screen().contents());
                    processed = cut;
                }
                thread_screen.lock().unwrap().process(&chunk[processed..]);
                tail = joined[joined.len().saturating_sub(FRAME_END.len() - 1)..].to_vec();
                let mut output = thread_output.lock().unwrap();
                output.extend_from_slice(&buffer[..read]);
                let queries = output
                    .windows(DEVICE_ATTRIBUTES_QUERY.len())
                    .filter(|window| *window == DEVICE_ATTRIBUTES_QUERY)
                    .count();
                for _ in answered..queries {
                    let _ = thread_writer.lock().unwrap().write_all(b"\x1b[?62c");
                }
                answered = queries;
            }
        });
        Self {
            screen,
            frame,
            output,
            writer,
            child,
            _master: pair.master,
            _config_home: config_home,
        }
    }

    fn contents(&self) -> String {
        self.screen.lock().unwrap().screen().contents()
    }

    /// Waits until a complete frame satisfies `check`, and returns that frame.
    fn wait_until(&self, what: &str, check: impl Fn(&str) -> bool) -> String {
        let started = Instant::now();
        loop {
            let frame = self.frame.lock().unwrap().clone();
            if let Some(frame) = frame.filter(|frame| check(frame)) {
                return frame;
            }
            assert!(
                started.elapsed() < TIMEOUT,
                "no frame showed {what}:\n{}",
                self.contents()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn wait_for(&self, text: &str) -> String {
        self.wait_until(&format!("{text:?}"), |frame| frame.contains(text))
    }

    /// Waits for `text` anywhere on the screen, for output printed outside the TUI.
    fn wait_for_output(&self, text: &str) {
        let started = Instant::now();
        while !self.contents().contains(text) {
            assert!(
                started.elapsed() < TIMEOUT,
                "the screen never showed {text:?}:\n{}",
                self.contents()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn send(&self, bytes: &[u8]) {
        let mut writer = self.writer.lock().unwrap();
        writer.write_all(bytes).unwrap();
        writer.flush().unwrap();
    }

    fn wait_exit(&mut self) -> ExitStatus {
        let started = Instant::now();
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status;
            }
            assert!(
                started.elapsed() < TIMEOUT,
                "corex did not exit:\n{}",
                self.contents()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Waits until the terminal has read everything corex wrote before exiting.
    fn output_after_exit(&self) -> Vec<u8> {
        std::thread::sleep(Duration::from_millis(200));
        self.output.lock().unwrap().clone()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
    }
}

/// `src/app.rs` has three hunks, taller than the screen, and `README.md` is new.
fn review() -> Repo {
    let repo = Repo::new();
    repo.write("src/app.rs", lines(200));
    repo.commit_all("base");
    let changed = replace_line(
        &replace_line(&lines(200), 3, "fn top() {}"),
        100,
        "fn middle() {}",
    );
    repo.write("src/app.rs", replace_line(&changed, 197, "fn bottom() {}"));
    repo.write("README.md", "# demo\n");
    repo
}

/// The screen without its top bar, which shows the temporary repository path.
fn below_top_bar(contents: &str) -> String {
    contents.lines().skip(1).collect::<Vec<_>>().join("\n")
}

#[test]
fn shows_the_review_and_restores_the_terminal_on_quit() {
    let repo = review();
    let mut session = Session::start(&repo, &[], None);
    let screen = session.wait_for("fn top() {}");
    assert!(screen.lines().next().unwrap().contains("Local changes"));
    insta::assert_snapshot!(below_top_bar(&screen));

    session.send(b"q");
    assert!(session.wait_exit().success());
    let output = session.output_after_exit();
    let has = |sequence: &[u8]| {
        output
            .windows(sequence.len())
            .any(|window| window == sequence)
    };
    assert!(has(b"\x1b[?1049l"), "the alternate screen is left");
    assert!(has(b"\x1b[?1000l"), "mouse reporting is turned off");
}

#[test]
fn keys_and_the_mouse_move_through_the_review() {
    let repo = review();
    let session = Session::start(&repo, &[], None);
    let first = session.wait_for("fn top() {}");
    assert!(
        !first.contains("# demo"),
        "README.md starts below the screen"
    );

    session.send(b"G");
    session.wait_until("the bottom", |frame| {
        frame.contains("# demo") && !frame.contains("fn top() {}")
    });
    session.send(b"g");
    let top = session.wait_until("the top again", |frame| {
        frame.contains("fn top() {}") && !frame.contains("# demo")
    });

    // SGR mouse reports: wheel down three times over the diff.
    session.send(b"\x1b[<65;60;10M\x1b[<65;60;10M\x1b[<65;60;10M");
    session.wait_until("a scrolled diff", |frame| {
        frame != top && !frame.contains("fn top() {}")
    });

    session.send(b"\t");
    session.wait_for(" select ");
}

#[test]
fn help_opens_and_ctrl_c_quits_from_it() {
    let repo = review();
    let mut session = Session::start(&repo, &[], None);
    session.wait_for("fn top() {}");
    session.send(b"?");
    session.wait_for(" Keys ");
    session.send(b"\x03");
    assert!(session.wait_exit().success());
}

#[test]
fn an_invalid_config_stops_with_a_message() {
    let repo = review();
    let mut session = Session::start(&repo, &[], Some("[keys]\nnext_file = \"j\"\n"));
    assert!(!session.wait_exit().success());
    session.wait_for_output("keys.scroll_down and keys.next_file both use \"j\"");
}

#[test]
fn a_clean_repository_shows_that_there_is_nothing_to_review() {
    let repo = Repo::new();
    repo.write("a.txt", "a\n");
    repo.commit_all("base");
    let mut session = Session::start(&repo, &[], None);
    session.wait_for("No changes to review.");
    session.send(b"q");
    assert!(session.wait_exit().success());
}

#[test]
fn a_walkthrough_file_opens_the_walkthrough_view() {
    let repo = review();
    // Outside the repository so the file isn't itself a change.
    let outside = TempDir::new().unwrap();
    let file = outside.path().join("walkthrough.json");
    let walkthrough = r#"{
        "title": "Tidy app", "focus": "Check the renamed functions.",
        "chapters": [
            { "id": "edges", "title": "Edges", "stops": [
                { "id": "top", "title": "Name the top", "prose": "Adds `top`.", "hunkIds": ["src/app.rs:unstaged:h1"] },
                { "id": "bottom", "title": "Name the bottom", "prose": "Adds `bottom`.", "hunkIds": ["src/app.rs:unstaged:h3"] }
            ] }
        ]
    }"#;
    std::fs::write(&file, walkthrough).unwrap();

    let mut session = Session::start(&repo, &["--walkthrough-file", file.to_str().unwrap()], None);
    let first = session.wait_for("Next: Name the bottom");
    assert!(first.contains("EDGES") && first.contains("1  Name the top"));

    session.send(b"n");
    session.wait_for("Next: Support");
    session.send(b"w");
    session.wait_until("the file tree", |frame| {
        frame
            .lines()
            .next()
            .is_some_and(|top| top.contains("tree ·"))
    });
    session.send(b"q");
    assert!(session.wait_exit().success());
}

#[test]
fn viewed_marks_survive_a_restart() {
    let repo = review();
    let state_home = TempDir::new().unwrap();
    let mut session = Session::start_with_state(&repo, &[], None, &state_home);
    session.wait_for("▾ src/app.rs");
    session.send(b"v");
    session.wait_for("▸ src/app.rs");
    session.send(b"q");
    assert!(session.wait_exit().success());

    let mut session = Session::start_with_state(&repo, &[], None, &state_home);
    session.wait_for("▸ src/app.rs");
    session.send(b"q");
    assert!(session.wait_exit().success());
    assert!(state_home.path().join("corex/viewed.json").exists());
}

#[test]
fn the_config_sets_the_starting_diff_style() {
    let repo = review();
    let mut session = Session::start(
        &repo,
        &[],
        Some("diff_style = \"unified\"\ntheme = \"light\"\n"),
    );
    session.wait_for("unified");
    session.send(b"q");
    assert!(session.wait_exit().success());
}
