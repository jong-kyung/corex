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

struct Session {
    screen: Arc<Mutex<vt100::Parser>>,
    output: Arc<Mutex<Vec<u8>>>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    child: Box<dyn Child + Send + Sync>,
    _master: Box<dyn MasterPty + Send>,
    _config_home: TempDir,
}

impl Session {
    /// Starts corex in `repo` with its own config home, so the user's config can't leak in.
    fn start(repo: &Repo, args: &[&str], config: Option<&str>) -> Self {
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
        let child = pair.slave.spawn_command(command).unwrap();
        drop(pair.slave);

        let screen = Arc::new(Mutex::new(vt100::Parser::new(
            ROWS.try_into().unwrap(),
            COLS.try_into().unwrap(),
            0,
        )));
        let output = Arc::new(Mutex::new(Vec::new()));
        let writer = Arc::new(Mutex::new(pair.master.take_writer().unwrap()));
        let mut reader = pair.master.try_clone_reader().unwrap();
        let (thread_screen, thread_output, thread_writer) =
            (screen.clone(), output.clone(), writer.clone());
        std::thread::spawn(move || {
            let mut buffer = [0; 4096];
            let mut answered = 0;
            while let Ok(read) = reader.read(&mut buffer) {
                if read == 0 {
                    break;
                }
                thread_screen.lock().unwrap().process(&buffer[..read]);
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

    /// Waits until the screen shows `text`, and returns the screen.
    fn wait_for(&self, text: &str) -> String {
        let started = Instant::now();
        loop {
            let contents = self.contents();
            if contents.contains(text) {
                return contents;
            }
            assert!(
                started.elapsed() < TIMEOUT,
                "the screen never showed {text:?}:\n{contents}"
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
    session.wait_for("fn top() {}");

    session.send(b"G");
    session.wait_for("fn bottom() {}");
    session.send(b"g");
    session.wait_for("fn top() {}");

    // SGR mouse reports: wheel down three times over the diff.
    let before = session.contents();
    session.send(b"\x1b[<65;60;10M\x1b[<65;60;10M\x1b[<65;60;10M");
    let started = Instant::now();
    while session.contents() == before {
        assert!(started.elapsed() < TIMEOUT, "the wheel did not scroll");
        std::thread::sleep(Duration::from_millis(20));
    }

    session.send(b"\t");
    session.wait_for(" select ");
}

#[test]
fn help_opens_and_ctrl_c_quits_from_it() {
    let repo = review();
    let mut session = Session::start(&repo, &[], None);
    session.wait_for("fn top() {}");
    session.send(b"?");
    session.wait_for("quit, always");
    session.send(b"\x03");
    assert!(session.wait_exit().success());
}

#[test]
fn an_invalid_config_stops_with_a_message() {
    let repo = review();
    let mut session = Session::start(&repo, &[], Some("[keys]\nnext_file = \"j\"\n"));
    assert!(!session.wait_exit().success());
    session.wait_for("keys.scroll_down and keys.next_file both use \"j\"");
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
