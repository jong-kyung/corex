use std::path::PathBuf;

use corex_core::repo::{ChangedFile, FileStatus, LoadState, ReviewState, Section, SectionKind};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};

use corex::tui::app::{App, Focus};
use corex::tui::rows::DiffStyle;
use corex::tui::tree::{Entry, build};
use corex::tui::view;

fn section(id: &str, kind: SectionKind, patch: &str) -> Section {
    Section {
        id: id.into(),
        kind,
        patch: patch.into(),
        binary: false,
        load_state: LoadState::Ready,
        summary: None,
    }
}

fn file(path: &str, status: FileStatus, sections: Vec<Section>) -> ChangedFile {
    ChangedFile {
        path: path.into(),
        old_path: None,
        status,
        generated: false,
        sections,
    }
}

/// Four files in review order: a binary, a file with staged and unstaged edits, a file
/// with two hunks, and a new file.
fn review() -> ReviewState {
    let binary = Section {
        load_state: LoadState::Binary,
        binary: true,
        summary: Some("Binary file changed.".into()),
        ..section("assets/logo.png:unstaged", SectionKind::Unstaged, "")
    };
    let main = "diff --git a/src/main.rs b/src/main.rs\n--- a/src/main.rs\n+++ b/src/main.rs\n\
        @@ -1,4 +1,4 @@\n fn main() {\n-    println!(\"hi\");\n+    println!(\"hello\");\n+    run();\n }\n \n\
        @@ -40,3 +41,2 @@ fn run() {\n     let a = 1;\n-    let b = 2;\n \tdone(a);\n";
    let files = vec![
        file("assets/logo.png", FileStatus::Untracked, vec![binary]),
        file(
            "src/lib.rs",
            FileStatus::Modified,
            vec![
                section(
                    "src/lib.rs:staged",
                    SectionKind::Staged,
                    "@@ -1 +1 @@\n-pub mod a;\n+pub mod b;\n",
                ),
                section(
                    "src/lib.rs:unstaged",
                    SectionKind::Unstaged,
                    "@@ -1 +1,2 @@\n pub mod b;\n+pub mod c;\n",
                ),
            ],
        ),
        file(
            "src/main.rs",
            FileStatus::Modified,
            vec![section("src/main.rs:unstaged", SectionKind::Unstaged, main)],
        ),
        file(
            "README.md",
            FileStatus::Untracked,
            vec![section(
                "README.md:unstaged",
                SectionKind::Unstaged,
                "@@ -0,0 +1,2 @@\n+# corex\n+\x1b[31mred\n",
            )],
        ),
    ];
    ReviewState {
        root: PathBuf::from("/work/corex"),
        files,
    }
}

fn app(style: DiffStyle) -> App {
    App::new(review(), "Local changes".into(), style)
}

fn render(app: &mut App, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| view::draw(frame, app)).unwrap();
    terminal.backend().to_string()
}

fn press(app: &mut App, code: KeyCode) {
    app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
}

#[test]
fn split_view() {
    insta::assert_snapshot!(render(&mut app(DiffStyle::Split), 110, 30));
}

#[test]
fn unified_view() {
    insta::assert_snapshot!(render(&mut app(DiffStyle::Unified), 110, 30));
}

#[test]
fn file_focus_and_help() {
    let mut app = app(DiffStyle::Split);
    render(&mut app, 110, 30);
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Char('j'));
    press(&mut app, KeyCode::Char('j'));
    press(&mut app, KeyCode::Char('?'));
    insta::assert_snapshot!(render(&mut app, 110, 30));
}

#[test]
fn empty_review() {
    let state = ReviewState {
        root: PathBuf::from("/work/corex"),
        files: Vec::new(),
    };
    let mut app = App::new(state, "Local changes".into(), DiffStyle::Split);
    let screen = render(&mut app, 60, 6);
    assert!(screen.contains("No changes to review."));
    press(&mut app, KeyCode::Char('n'));
    press(&mut app, KeyCode::Char(']'));
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Char('G'));
}

#[test]
fn keys_move_between_files_and_hunks() {
    let mut app = app(DiffStyle::Unified);
    render(&mut app, 110, 12);
    let starts = app.rows.file_starts.clone();

    press(&mut app, KeyCode::Char('n'));
    assert_eq!((app.scroll, app.selected), (starts[1], 1));
    press(&mut app, KeyCode::Char('j'));
    press(&mut app, KeyCode::Char('p'));
    assert_eq!(
        app.scroll, starts[1],
        "p goes to the start of the current file first"
    );
    press(&mut app, KeyCode::Char('p'));
    assert_eq!(app.scroll, starts[0]);

    press(&mut app, KeyCode::Char(']'));
    assert_eq!(app.scroll, app.rows.hunk_starts[0]);
    press(&mut app, KeyCode::Char('s'));
    assert_eq!(
        (app.style, app.selected),
        (DiffStyle::Split, 1),
        "switching style keeps the file"
    );

    press(&mut app, KeyCode::Char('G'));
    let bottom = app.scroll;
    press(&mut app, KeyCode::Char('j'));
    assert_eq!(app.scroll, bottom, "scrolling stops at the end");
    press(&mut app, KeyCode::Char('q'));
    assert!(app.quit);
}

#[test]
fn mouse_selects_files_and_scrolls() {
    // Short enough that the diff scrolls; the tree still shows five entries.
    let mut app = app(DiffStyle::Split);
    render(&mut app, 110, 12);
    let click = |row| MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 2,
        row,
        modifiers: KeyModifiers::NONE,
    };
    // The tree starts at row 1: `assets/`, `logo.png`, `src/`, `lib.rs`, `main.rs`.
    app.handle_mouse(click(5));
    assert_eq!(
        (app.selected, app.focus, app.scroll),
        (2, Focus::Files, app.rows.file_starts[2])
    );

    let wheel = MouseEvent {
        kind: MouseEventKind::ScrollUp,
        column: 60,
        row: 10,
        modifiers: KeyModifiers::NONE,
    };
    app.handle_mouse(wheel);
    assert_eq!(app.scroll, app.rows.file_starts[2] - 3);
}

#[test]
fn joins_single_directory_chains() {
    let paths = [
        "crates/core/src/a.rs",
        "crates/core/src/b.rs",
        "crates/core/tests/c.rs",
        "src/main.rs",
        "README.md",
    ];
    let files: Vec<ChangedFile> = paths
        .iter()
        .map(|path| ChangedFile {
            path: (*path).into(),
            old_path: None,
            status: FileStatus::Modified,
            generated: false,
            sections: Vec::new(),
        })
        .collect();
    let rows: Vec<String> = build(&files)
        .into_iter()
        .map(|entry| match entry {
            Entry::Directory { name, depth } => format!("{}{name}", "  ".repeat(depth)),
            Entry::File { name, depth, .. } => format!("{}{name}", "  ".repeat(depth)),
        })
        .collect();
    assert_eq!(
        rows,
        [
            "crates/core/",
            "  src/",
            "    a.rs",
            "    b.rs",
            "  tests/",
            "    c.rs",
            "src/",
            "  main.rs",
            "README.md"
        ]
    );
}
