use std::path::PathBuf;

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use rexview_core::repo::{ChangedFile, FileStatus, LoadState, ReviewState, Section, SectionKind};

use super::app::{App, Focus};
use super::highlight::Mode;
use super::keys::Keymap;
use super::rows::{DiffStyle, Row};
use super::view;
use super::viewed::Viewed;

fn section(id: &str, kind: SectionKind, patch: &str) -> Section {
    Section {
        id: id.into(),
        kind,
        patch: patch.into(),
        binary: false,
        load_state: LoadState::Ready,
        summary: None,
        identity: None,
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
                "@@ -0,0 +1,2 @@\n+# rexview\n+\x1b[31mred\n",
            )],
        ),
    ];
    ReviewState {
        pull_request: None,
        root: PathBuf::from("/work/rexview"),
        files,
    }
}

fn app(style: DiffStyle) -> App {
    App::new(
        review(),
        "Local changes".into(),
        style,
        Keymap::default(),
        Mode::Dark,
        None,
        Viewed::in_memory(),
    )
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
        pull_request: None,
        root: PathBuf::from("/work/rexview"),
        files: Vec::new(),
    };
    let mut app = App::new(
        state,
        "Local changes".into(),
        DiffStyle::Split,
        Keymap::default(),
        Mode::Dark,
        None,
        Viewed::in_memory(),
    );
    let screen = render(&mut app, 60, 6);
    assert!(screen.contains("No changes to review."));
    press(&mut app, KeyCode::Char('n'));
    press(&mut app, KeyCode::Char(']'));
    press(&mut app, KeyCode::Char('z'));
    press(&mut app, KeyCode::Char('v'));
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: app.diff_area.x + 2,
        row: app.diff_area.y,
        modifiers: KeyModifiers::NONE,
    });
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Char('G'));
}

#[test]
fn keys_move_between_files_and_hunks() {
    let mut app = app(DiffStyle::Unified);
    render(&mut app, 110, 12);
    let starts = app.rows.item_starts.clone();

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
    assert_eq!(app.cursor, app.rows.hunk_starts[0]);
    assert_eq!(
        app.scroll + 1,
        app.rows.hunk_starts[0],
        "the file's header held at the top leaves the hunk in view"
    );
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
        (2, Focus::Files, app.rows.item_starts[2])
    );

    let wheel = MouseEvent {
        kind: MouseEventKind::ScrollUp,
        column: 60,
        row: 10,
        modifiers: KeyModifiers::NONE,
    };
    app.handle_mouse(wheel);
    assert_eq!(app.scroll, app.rows.item_starts[2] - 3);
}

#[test]
fn next_file_reaches_every_file_when_the_review_fits_on_screen() {
    let mut app = app(DiffStyle::Split);
    render(&mut app, 110, 40);
    for expected in [1, 2, 3, 3] {
        press(&mut app, KeyCode::Char('n'));
        assert_eq!(app.selected, expected);
    }
    for expected in [2, 1, 0] {
        press(&mut app, KeyCode::Char('p'));
        assert_eq!(app.selected, expected);
    }
}

#[test]
fn wheel_scrolling_the_tree_is_not_undone_by_the_selection() {
    // Four of the six tree rows fit, so the tree scrolls at most two rows.
    let mut app = app(DiffStyle::Split);
    render(&mut app, 110, 11);
    let at = |kind, row| MouseEvent {
        kind,
        column: 2,
        row,
        modifiers: KeyModifiers::NONE,
    };
    app.handle_mouse(at(MouseEventKind::Down(MouseButton::Left), 2));
    assert_eq!(app.selected, 0);
    render(&mut app, 110, 11);

    app.handle_mouse(at(MouseEventKind::ScrollDown, 2));
    render(&mut app, 110, 11);
    assert_eq!(
        app.tree_scroll, 2,
        "the tree stays where the wheel moved it"
    );
}

#[test]
fn committed_sections_are_labeled_apart_from_local_ones() {
    let committed = section("a.rs:0123", SectionKind::Commit, "@@ -1 +1 @@\n-a\n+b\n");
    let local = section(
        "a.rs:unstaged",
        SectionKind::Unstaged,
        "@@ -1 +1 @@\n-b\n+c\n",
    );
    let state = ReviewState {
        pull_request: None,
        root: PathBuf::from("/work/rexview"),
        files: vec![file("a.rs", FileStatus::Modified, vec![committed, local])],
    };
    let screen = render(
        &mut App::new(
            state,
            "Branch".into(),
            DiffStyle::Unified,
            Keymap::default(),
            Mode::Dark,
            None,
            Viewed::in_memory(),
        ),
        80,
        12,
    );
    let labels: Vec<&str> = screen
        .lines()
        .filter(|line| line.contains("Committed") || line.contains("Unstaged"))
        .collect();
    assert_eq!(labels.len(), 2);
    assert!(labels[0].contains("Committed") && labels[1].contains("Unstaged"));
}

#[test]
fn long_lines_scroll_sideways_to_their_end() {
    let long = format!("{}END", "x".repeat(120));
    let patch = format!("@@ -1 +1 @@\n-{long}\n+{}\n", long.replace("END", "FIN"));
    let state = ReviewState {
        pull_request: None,
        root: PathBuf::from("/work/rexview"),
        files: vec![file(
            "a.rs",
            FileStatus::Modified,
            vec![section("a.rs:unstaged", SectionKind::Unstaged, &patch)],
        )],
    };
    let mut app = App::new(
        state,
        "Local changes".into(),
        DiffStyle::Unified,
        Keymap::default(),
        Mode::Dark,
        None,
        Viewed::in_memory(),
    );
    let screen = render(&mut app, 80, 10);
    assert!(
        !screen.contains("FIN"),
        "the end of the line is cut off at first"
    );

    for _ in 0..30 {
        press(&mut app, KeyCode::Char('l'));
    }
    let max = app.scroll_x;
    assert!(
        max > 0 && max == app.max_scroll_x(),
        "scrolling stops at the longest line"
    );
    let screen = render(&mut app, 80, 10);
    assert!(screen.contains("FIN") && screen.contains(&format!("→{max}")));

    let at = |kind, modifiers| MouseEvent {
        kind,
        column: 60,
        row: 4,
        modifiers,
    };
    app.handle_mouse(at(MouseEventKind::ScrollUp, KeyModifiers::SHIFT));
    assert_eq!(app.scroll_x, max - 8);
    app.handle_mouse(at(MouseEventKind::ScrollLeft, KeyModifiers::NONE));
    press(&mut app, KeyCode::Char('h'));
    assert_eq!(app.scroll_x, max - 24);
}

#[test]
fn configured_keys_drive_actions_and_hints() {
    let config =
        crate::config::parse(r#"{"keys": {"next_file": ["x", "é"], "help": ""}}"#).unwrap();
    let keymap = Keymap::new(&config.keys).unwrap();
    let mut app = App::new(
        review(),
        "Local changes".into(),
        DiffStyle::Unified,
        keymap,
        Mode::Dark,
        None,
        Viewed::in_memory(),
    );
    let screen = render(&mut app, 110, 12);
    assert!(
        screen.contains(" x/p file "),
        "the hint shows the configured key"
    );
    assert!(!screen.contains("help"), "an unbound action drops its hint");

    press(&mut app, KeyCode::Char('n'));
    assert_eq!(app.selected, 0, "the replaced default no longer works");
    press(&mut app, KeyCode::Char('é'));
    assert_eq!(app.selected, 1);
    press(&mut app, KeyCode::Char('?'));
    assert!(!app.show_help);

    // Ctrl-C quits even though no action lists it.
    app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert!(app.quit);
}

#[test]
fn help_scrolls_in_short_terminals() {
    let mut app = app(DiffStyle::Split);
    press(&mut app, KeyCode::Char('?'));
    let screen = render(&mut app, 110, 14);
    assert!(screen.contains("Keys · j/k to scroll"));
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column: 60,
        row: 5,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(
        (app.help_scroll, app.scroll),
        (1, 0),
        "the wheel scrolls the help, not the diff"
    );
    app.help_scroll = 0;
    assert!(
        !screen.contains("quit, always"),
        "the last line starts below the screen"
    );

    for _ in 0..30 {
        press(&mut app, KeyCode::Char('j'));
    }
    let screen = render(&mut app, 110, 14);
    assert!(
        app.show_help && screen.contains("quit, always"),
        "scrolling reaches the last line"
    );
    assert_eq!(
        app.help_scroll,
        super::keys::Action::ALL.len() + 1 - 12,
        "scrolling stops at the last line"
    );

    press(&mut app, KeyCode::Char('x'));
    assert!(!app.show_help, "other keys close the help");
    press(&mut app, KeyCode::Char('?'));
    app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert!(app.quit, "Ctrl-C quits even with the help open");
}

#[test]
fn changed_lines_get_syntax_colors_and_marked_words() {
    let patch = "@@ -1 +1 @@\n-let total = price * 2;\n+let total = price * quantity;\n";
    let state = ReviewState {
        pull_request: None,
        root: PathBuf::from("/work/rexview"),
        files: vec![file(
            "a.rs",
            FileStatus::Modified,
            vec![section("a.rs:unstaged", SectionKind::Unstaged, patch)],
        )],
    };
    let mut app = App::new(
        state,
        "Local changes".into(),
        DiffStyle::Unified,
        Keymap::default(),
        Mode::Light,
        None,
        Viewed::in_memory(),
    );
    let mut terminal = Terminal::new(TestBackend::new(90, 8)).unwrap();
    terminal.draw(|frame| view::draw(frame, &mut app)).unwrap();
    let buffer = terminal.backend().buffer();
    let palette = super::highlight::Palette::new(Mode::Light);

    let row = |needle: &str| locate(buffer, needle);
    let (x, y) = row("quantity");
    assert_eq!(
        buffer[(x, y)].bg,
        palette.added_word,
        "the changed word is marked"
    );
    let (x, y) = row("+let");
    assert_eq!(buffer[(x, y)].fg, palette.added_sign);
    assert_eq!(
        buffer[(x + 1, y)].bg,
        palette.added_line,
        "unchanged words keep the line color"
    );
    assert!(
        matches!(buffer[(x + 1, y)].fg, ratatui::style::Color::Rgb(..)),
        "code gets syntax colors"
    );
    let (x, y) = row("2;");
    assert_eq!(
        (buffer[(x, y)].bg, buffer[(x + 1, y)].bg),
        (palette.deleted_word, palette.deleted_line)
    );
}

#[test]
fn context_lines_keep_each_sides_syntax_colors() {
    // Deleting the comment markers turns the unchanged line from comment into code.
    let patch = "@@ -1,3 +1 @@\n-/*\n let a = 1;\n-*/\n";
    let files = vec![file(
        "a.rs",
        FileStatus::Modified,
        vec![section("a.rs:unstaged", SectionKind::Unstaged, patch)],
    )];
    let code = super::rows::highlight(&files, &super::highlight::Highlighter::new(Mode::Dark));
    let context = &code[0][0][0].lines[1];
    let old = context.old_colors.as_ref().expect("the old side differs");
    assert_eq!(old.len(), 1, "the old side is one comment color");
    assert!(context.colors.len() > 1, "the new side colors the code");
}

/// Three stops in two chapters over [`review`]. The second hunk of `src/main.rs` and the
/// binary are left out, so they land in support.
fn walkthrough_app() -> App {
    walkthrough_app_with(Viewed::in_memory())
}

fn walkthrough_app_with(viewed: Viewed) -> App {
    let state = review();
    let input = serde_json::json!({
        "title": "Greet and tidy",
        "focus": "Check that the greeting and the module swap agree.",
        "chapters": [
            { "id": "core", "title": "Core", "stops": [
                {
                    "id": "greet", "title": "Greet louder", "importance": "critical",
                    "prose": "Changes the greeting and calls `run` once the greeting is printed, so the program keeps going.",
                    "hunkIds": ["src/main.rs:unstaged:h1"],
                    "notes": [{ "hunkId": "src/main.rs:unstaged:h1", "body": "The new greeting." }]
                },
                {
                    "id": "swap", "title": "Swap modules", "prose": "Moves from `a` to `c` in two steps.",
                    "hunkIds": ["src/lib.rs:staged:h1", "src/lib.rs:unstaged:h1"]
                }
            ] },
            { "id": "docs", "title": "Docs", "stops": [
                { "id": "readme", "title": "Explain", "importance": "context", "prose": "Adds a README.", "hunkIds": ["README.md:unstaged:h1"] }
            ] }
        ]
    });
    let walkthrough = rexview_core::walkthrough::normalize(&input, &state.files).unwrap();
    App::new(
        state,
        "Local changes".into(),
        DiffStyle::Unified,
        Keymap::default(),
        Mode::Dark,
        Some(walkthrough),
        viewed,
    )
}

#[test]
fn walkthrough_view() {
    insta::assert_snapshot!(render(&mut walkthrough_app(), 110, 34));
}

#[test]
fn walkthrough_keys_move_by_stop_and_chapter_and_switch_views() {
    let mut app = walkthrough_app();
    render(&mut app, 110, 12);
    assert_eq!(
        (app.selected, app.visited.clone()),
        (0, vec![true, false, false, false])
    );

    press(&mut app, KeyCode::Char('n'));
    assert_eq!(app.selected, 1);
    press(&mut app, KeyCode::Char('}'));
    assert_eq!(app.selected, 2, "the next chapter starts at the third stop");
    press(&mut app, KeyCode::Char('}'));
    assert_eq!(app.selected, 3, "support comes last");
    assert_eq!(app.visited, vec![true, true, true, true]);
    press(&mut app, KeyCode::Char('{'));
    assert_eq!(app.selected, 2);
    press(&mut app, KeyCode::Char('{'));
    assert_eq!(
        app.selected, 0,
        "the previous chapter starts at the first stop"
    );

    press(&mut app, KeyCode::Char('n'));
    press(&mut app, KeyCode::Char('w'));
    assert_eq!((app.view, app.selected), (super::app::View::Tree, 0));
    press(&mut app, KeyCode::Char('n'));
    press(&mut app, KeyCode::Char('w'));
    assert_eq!(
        (app.view, app.selected),
        (super::app::View::Walkthrough, 1),
        "each view keeps its place"
    );
    let screen = render(&mut app, 110, 12);
    assert!(screen.contains("Swap modules"));
}

#[test]
fn clicking_a_stop_in_the_outline_selects_it() {
    let mut app = walkthrough_app();
    let screen = render(&mut app, 110, 34);
    let row = screen
        .lines()
        .position(|line| line.contains("3 Explain"))
        .unwrap() as u16;
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 3,
        row,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!((app.selected, app.focus), (2, Focus::Files));
}

#[test]
fn long_walkthrough_notes_wrap_instead_of_being_cut() {
    let state = review();
    let note = "This note explains the greeting in enough words that it cannot fit on one line of a narrow pane, so it ends with FINALWORD.";
    let input = serde_json::json!({ "chapters": [{ "id": "c", "stops": [{
        "hunkIds": ["src/main.rs:unstaged:h1"], "prose": "p",
        "notes": [{ "hunkId": "src/main.rs:unstaged:h1", "body": note }]
    }] }] });
    let walkthrough = rexview_core::walkthrough::normalize(&input, &state.files).unwrap();
    let mut app = App::new(
        state,
        "Local changes".into(),
        DiffStyle::Unified,
        Keymap::default(),
        Mode::Dark,
        Some(walkthrough),
        Viewed::in_memory(),
    );
    let screen = render(&mut app, 80, 30);
    assert!(
        screen.contains("FINALWORD."),
        "the end of the note shows:\n{screen}"
    );
}

#[test]
fn switching_style_in_one_view_keeps_the_other_views_place() {
    let mut app = walkthrough_app();
    render(&mut app, 110, 12);
    press(&mut app, KeyCode::Char('s'));
    press(&mut app, KeyCode::Char('n'));
    press(&mut app, KeyCode::Char('j'));
    assert_eq!(app.selected, 1);
    let offset = app.cursor - app.rows.item_starts[1];

    press(&mut app, KeyCode::Char('w'));
    press(&mut app, KeyCode::Char('s'));
    press(&mut app, KeyCode::Char('w'));
    render(&mut app, 110, 12);
    let (start, end) = (app.rows.item_starts[1], app.rows.item_starts[2]);
    assert_eq!(app.selected, 1);
    assert!(
        (start..end).contains(&app.cursor),
        "row {} is inside the second stop, rows {start}..{end}",
        app.cursor
    );
    assert_eq!(
        app.cursor,
        start + offset,
        "the offset into the stop survives"
    );
}

#[test]
fn prose_wraps_to_narrow_panes_without_losing_characters() {
    let state = review();
    let input = serde_json::json!({ "chapters": [{ "id": "c", "stops": [{
        "hunkIds": ["src/main.rs:unstaged:h1"], "prose": "ABCDEFGHIJKLMNOPQRST"
    }] }] });
    let walkthrough = rexview_core::walkthrough::normalize(&input, &state.files).unwrap();
    let mut app = App::new(
        state,
        "Local changes".into(),
        DiffStyle::Unified,
        Keymap::default(),
        Mode::Dark,
        Some(walkthrough),
        Viewed::in_memory(),
    );
    // A 30-column terminal leaves a 20-cell main pane, less the prose indent.
    let screen = render(&mut app, 30, 20);
    assert!(
        screen.contains("RST"),
        "the end of the word wraps instead of being cut:\n{screen}"
    );
}

#[test]
fn viewed_files_collapse_in_the_tree() {
    let mut app = app(DiffStyle::Unified);
    render(&mut app, 110, 30);
    press(&mut app, KeyCode::Char('n'));
    let rows = app.rows.rows.len();
    press(&mut app, KeyCode::Char('v'));
    let screen = render(&mut app, 110, 30);
    assert!(app.marks.files[1], "the file on top, src/lib.rs, is viewed");
    assert!(app.rows.rows.len() < rows, "its rows collapse");
    assert!(screen.contains("▸ src/lib.rs") && screen.contains("[✓] Viewed"));
    assert!(screen.contains("✓ lib.rs"), "the tree marks it");

    press(&mut app, KeyCode::Char('v'));
    assert!(!app.marks.files[1]);
    assert_eq!(app.rows.rows.len(), rows);
}

#[test]
fn card_checkboxes_mark_hunks_and_the_rest_of_a_header_folds() {
    let mut app = walkthrough_app();
    render(&mut app, 110, 40);
    let click = |app: &mut App, line: &str, column: u16| {
        let screen = render(app, 110, 40);
        let row = screen.lines().position(|text| text.contains(line)).unwrap();
        app.handle_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row: row as u16,
            modifiers: KeyModifiers::NONE,
        });
        render(app, 110, 40)
    };
    let screen = render(&mut app, 110, 40);
    let checkbox = checkbox_column(screen.lines().find(|line| line.contains("Viewed")).unwrap());
    // The second stop has two cards for src/lib.rs: staged, then unstaged. Its title and
    // prose don't take the cursor, so it rests on the first card.
    press(&mut app, KeyCode::Char('n'));
    press(&mut app, KeyCode::Char('v'));
    let screen = render(&mut app, 110, 40);
    assert!(!app.marks.files[1], "only the staged card is viewed");
    assert!(screen.contains("▸ src/lib.rs · staged"), "{screen}");

    // The line counts before the checkbox fold, as the rest of the header does.
    let counts = checkbox - 4;
    let screen = click(&mut app, "▾ src/lib.rs · unstaged", counts);
    assert!(!app.marks.files[1] && screen.contains("▸ src/lib.rs · unstaged"));
    // The unstaged card's checkbox marks it, and with it the whole file.
    let screen = click(&mut app, "▸ src/lib.rs · unstaged", checkbox);
    assert!(app.marks.files[1]);
    assert!(screen.contains("▸ src/lib.rs · unstaged"));

    // The rest of a header unfolds a viewed card, and z folds it again.
    let screen = click(&mut app, "▸ src/lib.rs · staged", 60);
    assert!(app.marks.files[1], "unfolding leaves it viewed");
    assert!(screen.contains("▾ src/lib.rs · staged"), "{screen}");
    press(&mut app, KeyCode::Char('z'));
    let screen = render(&mut app, 110, 40);
    assert!(screen.contains("▸ src/lib.rs · staged"));

    press(&mut app, KeyCode::Char('w'));
    let screen = render(&mut app, 110, 40);
    assert!(
        screen.contains("▸ src/lib.rs"),
        "the tree shows the file folded"
    );
    // A viewed file unfolds and stays viewed, and unmarking it lets the fold go.
    let screen = click(&mut app, "▸ src/lib.rs", 60);
    assert!(
        app.marks.files[1] && screen.contains("▾ src/lib.rs"),
        "{screen}"
    );
    press(&mut app, KeyCode::Char('v'));
    press(&mut app, KeyCode::Char('v'));
    let screen = render(&mut app, 110, 40);
    assert!(
        app.marks.files[1] && screen.contains("▸ src/lib.rs"),
        "marking it again folds it"
    );
}

#[test]
fn folding_leaves_viewed_alone_and_lapses_when_the_file_changes() {
    let mut app = app(DiffStyle::Unified);
    render(&mut app, 110, 30);
    press(&mut app, KeyCode::Char('n'));
    let rows = app.rows.rows.len();
    press(&mut app, KeyCode::Char('j'));
    press(&mut app, KeyCode::Char('z'));
    let screen = render(&mut app, 110, 30);
    assert!(!app.marks.files[1], "folding marks nothing");
    assert!(app.rows.rows.len() < rows);
    assert!(screen.contains("▸ src/lib.rs") && screen.contains("[ ] Viewed"));
    assert_eq!(
        app.cursor, app.rows.item_starts[1],
        "the cursor rests on the header"
    );

    // A refresh keeps the fold of a file that didn't change, and lets go of one that did.
    app.reload(review());
    assert!(render(&mut app, 110, 30).contains("▸ src/lib.rs"));
    let mut changed = review();
    changed.files[1].sections[1].patch.push_str("+pub mod d;\n");
    app.reload(changed);
    assert!(render(&mut app, 110, 30).contains("▾ src/lib.rs"));
}

#[test]
fn the_header_of_the_file_being_read_stays_at_the_top() {
    let mut app = app(DiffStyle::Unified);
    render(&mut app, 110, 12);
    let main = app.rows.item_starts[2];
    // Two rows into src/main.rs, the top row shows its header.
    app.scroll = main + 2;
    app.cursor = main + 4;
    let screen = render(&mut app, 110, 12);
    let top = screen.lines().nth(1).unwrap();
    assert!(
        top.contains("▾ src/main.rs") && top.contains("[ ] Viewed"),
        "{screen}"
    );

    // Clicking its checkbox marks the file, as on the header itself.
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: checkbox_column(top),
        row: app.diff_area.y,
        modifiers: KeyModifiers::NONE,
    });
    assert!(app.marks.files[2]);
    assert_eq!(app.cursor, app.rows.item_starts[2]);
}

#[test]
fn walkthrough_prose_takes_no_cursor_and_the_wheel_reads_it() {
    let mut app = walkthrough_app();
    render(&mut app, 110, 40);
    assert!(
        matches!(app.rows.rows[app.cursor], Row::Card { .. }),
        "the walkthrough opens on its first card, past the stop's title and prose"
    );
    // Clicking prose does nothing.
    let cursor = app.cursor;
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 60,
        row: app.diff_area.y + 1,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.cursor, cursor);
    assert!(app.composer.is_none());

    // Moving up from the second stop's first card steps over its prose to the first
    // stop's code.
    press(&mut app, KeyCode::Char('n'));
    let card = app.cursor;
    press(&mut app, KeyCode::Char('k'));
    assert!(matches!(app.rows.rows[app.cursor], Row::Line(_)));
    assert!(app.selected == 0 && app.cursor < card);
}

#[test]
fn a_shortened_path_leaves_a_space_before_the_style() {
    let mut app = app(DiffStyle::Split);
    app.state.root = PathBuf::from(format!("/work/{}/rexview", "deep/".repeat(30)));
    let screen = render(&mut app, 80, 10);
    let top = screen.lines().next().unwrap();
    assert!(top.contains("…"), "the path is shortened: {top}");
    assert!(top.contains("Local changes split"), "{top}");
}

#[test]
fn status_reports_follow_the_program_status_protocol() {
    assert_eq!(
        super::status_report("working", "Writing\na walkthrough"),
        "\x1b]7501;state=working:app=rexview:msg=V3JpdGluZyBhIHdhbGt0aHJvdWdo\x1b\\"
    );
    let long = super::status_report("error", &"é".repeat(2_000));
    let message = long
        .split("msg=")
        .nth(1)
        .unwrap()
        .trim_end_matches("\x1b\\");
    assert!(message.len() <= 2_732, "the message stays within the limit");
}

#[test]
fn regenerating_waits_for_the_agent_at_work() {
    let mut app = app(DiffStyle::Unified);
    press(&mut app, KeyCode::Char('R'));
    assert!(!app.regenerate, "nothing to regenerate without an agent");
    app.can_regenerate = true;
    let screen = render(&mut app, 120, 20);
    assert!(screen.contains("R regenerate"));
    press(&mut app, KeyCode::Char('R'));
    assert!(app.regenerate);
    app.regenerate = false;
    app.status = Some(super::app::Status::Generating {
        agent: "claude".into(),
        progress: crate::agent::Progress::Waiting,
        started: std::time::Instant::now(),
    });
    press(&mut app, KeyCode::Char('R'));
    assert!(!app.regenerate, "an agent at work isn't started again");
    assert!(!render(&mut app, 120, 20).contains("R regenerate"));
}

#[test]
fn reloading_keeps_the_style_focus_and_selected_file() {
    let mut app = app(DiffStyle::Unified);
    render(&mut app, 110, 30);
    press(&mut app, KeyCode::Char('n'));
    press(&mut app, KeyCode::Char('n'));
    let path = app.state.files[app.selected].path.clone();
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Char('r'));
    assert!(app.refresh, "r asks for a refresh");
    // The session takes the request when it starts reading.
    app.refresh = false;

    let mut state = review();
    state.files.remove(0);
    app.reload(state);
    assert_eq!(app.state.files[app.selected].path, path);
    assert_eq!(app.style, DiffStyle::Unified);
    assert_eq!(app.focus, super::app::Focus::Files);
    assert!(!app.refresh && !app.changed);
}

#[test]
fn the_agent_status_leaves_room_for_the_hints() {
    let mut app = app(DiffStyle::Unified);
    app.status = Some(super::app::Status::Generating {
        agent: "claude".into(),
        progress: crate::agent::Progress::Thinking,
        started: std::time::Instant::now(),
    });
    let screen = render(&mut app, 140, 20);
    let bottom = screen.lines().last().unwrap();
    assert!(
        bottom.contains("Writing a walkthrough with claude: thinking") && bottom.contains("q quit"),
        "{bottom}"
    );
}

#[test]
fn reloading_a_walkthrough_keeps_the_trees_selected_file() {
    let mut app = walkthrough_app();
    render(&mut app, 110, 30);
    press(&mut app, KeyCode::Char('w'));
    press(&mut app, KeyCode::Char('n'));
    press(&mut app, KeyCode::Char('n'));
    let path = app.state.files[app.selected].path.clone();
    press(&mut app, KeyCode::Char('w'));

    // A refresh reloads the review, then opens the walkthrough again.
    let walkthrough = app.walkthrough.clone().unwrap();
    app.reload(review());
    app.open_walkthrough(walkthrough);
    press(&mut app, KeyCode::Char('w'));
    assert_eq!(app.state.files[app.selected].path, path);
}

#[test]
fn a_long_failure_leaves_room_for_the_change_notice() {
    let mut app = app(DiffStyle::Unified);
    app.status = Some(super::app::Status::Failed("x".repeat(300)));
    app.changed = true;
    let screen = render(&mut app, 100, 20);
    let bottom = screen.lines().last().unwrap();
    assert!(
        bottom.contains("Local changes detected: r refreshes"),
        "{bottom}"
    );
}

#[test]
fn asking_about_the_line_under_the_cursor() {
    let mut app = app(DiffStyle::Unified);
    app.agent = "claude".into();
    render(&mut app, 110, 30);
    press(&mut app, KeyCode::Char('n'));
    press(&mut app, KeyCode::Char('a'));
    assert!(
        app.composer.is_none(),
        "a file header has no line to ask about"
    );
    while app.target_at(app.cursor, false).is_none() {
        press(&mut app, KeyCode::Char('j'));
    }
    press(&mut app, KeyCode::Char('a'));
    let target = &app
        .composer
        .as_ref()
        .expect("a opens the composer")
        .target()
        .unwrap();
    assert_eq!(target.label(), "src/lib.rs:1 (old)", "the staged deletion");
    assert_eq!(target.section, 0);

    for character in "Why drop a?".chars() {
        press(&mut app, KeyCode::Char(character));
    }
    press(&mut app, KeyCode::Backspace);
    let screen = render(&mut app, 110, 30);
    assert!(
        screen.contains("Ask claude about src/lib.rs:1 (old)") && screen.contains("Why drop a")
    );
    press(&mut app, KeyCode::Enter);
    assert!(app.composer.is_none());
    assert_eq!(app.to_ask, [app.answers[0].id]);
    assert_eq!(app.answers[0].question, "Why drop a");
    let card = |app: &mut App| {
        let screen = render(app, 110, 30);
        let lines: Vec<String> = screen.lines().map(str::to_owned).collect();
        let line = lines
            .iter()
            .position(|line| line.contains("-pub mod a;"))
            .unwrap();
        lines[line + 1..].to_vec()
    };
    let below = card(&mut app);
    assert!(below[0].contains("┃ Git user"), "{below:?}");
    assert!(below[1].contains("┃ Why drop a"), "{below:?}");
    assert!(below[2].contains("┃ ◆ claude"), "{below:?}");
    assert!(below[3].contains("┃ Waiting for claude…"), "{below:?}");
    assert!(render(&mut app, 110, 30).contains("Asking claude: "));

    let id = app.answers[0].id;
    app.answer(
        id,
        Ok("This change replaces module a with b.\n\n- One\n  - Two".into()),
    );
    let below = card(&mut app);
    assert!(
        below[3].contains("┃ This change replaces module a with b."),
        "{below:?}"
    );
    assert!(
        below[5].contains("┃ - One") && below[6].contains("┃   - Two"),
        "{below:?}"
    );
    assert!(!render(&mut app, 110, 30).contains("Asking claude"));

    press(&mut app, KeyCode::Char('G'));
    press(&mut app, KeyCode::Char('A'));
    assert!(matches!(
        app.rows.rows[app.cursor],
        Row::Comment { reference: super::comments::CommentRef::Answer(at), .. } if at == id
    ));
    press(&mut app, KeyCode::Char('d'));
    assert!(app.answers.is_empty());
    assert!(!render(&mut app, 110, 30).contains("◆ claude"));
    press(&mut app, KeyCode::Char('A'));
    assert_eq!(app.notice.as_deref(), Some("No question asked yet."));
}

#[test]
fn each_line_keeps_its_last_question_until_its_code_changes() {
    let mut app = app(DiffStyle::Unified);
    app.agent = "claude".into();
    render(&mut app, 110, 30);
    let ask = |app: &mut App, line: &str, text: &str| {
        let row = app
            .rows
            .rows
            .iter()
            .position(|row| matches!(row, Row::Line(code) if code.line.text == line))
            .unwrap();
        move_to(app, row);
        press(app, KeyCode::Char('a'));
        if app.composer.is_none() {
            return;
        }
        for character in text.chars() {
            press(app, KeyCode::Char(character));
        }
        press(app, KeyCode::Enter);
    };
    ask(&mut app, "pub mod a;", "first");
    let first = app.answers[0].id;
    ask(&mut app, "pub mod c;", "elsewhere");
    assert_eq!(app.answers.len(), 2, "both lines wait at once");

    // The line still waits, so a asks nothing new there.
    ask(&mut app, "pub mod a;", "again");
    assert_eq!(app.notice.as_deref(), Some("Still waiting for claude."));
    assert_eq!(app.answers.len(), 2);

    // Once answered, a new question replaces the old one, whose late answer is dropped.
    app.answer(first, Ok("one".into()));
    app.notice = None;
    ask(&mut app, "pub mod a;", "second");
    let questions: Vec<&str> = app
        .answers
        .iter()
        .map(|asked| asked.question.as_str())
        .collect();
    assert_eq!(questions, ["elsewhere", "second"]);
    app.answer(first, Ok("late".into()));
    assert!(!render(&mut app, 110, 30).contains("late"));

    // A refresh keeps an answer whose line keeps its number and code, and drops the rest.
    let mut state = review();
    state.files[1].sections[1].patch = "@@ -1 +1,2 @@\n pub mod b;\n+pub mod d;\n".into();
    app.reload(state);
    let questions: Vec<&str> = app
        .answers
        .iter()
        .map(|asked| asked.question.as_str())
        .collect();
    assert_eq!(questions, ["second"]);
    let screen = render(&mut app, 110, 30);
    assert!(
        screen.contains("◆ claude") && screen.contains("┃ second"),
        "{screen}"
    );
}

#[test]
fn clicking_code_asks_about_that_side_of_the_line() {
    let mut app = app(DiffStyle::Split);
    let screen = render(&mut app, 120, 30);
    let row = screen
        .lines()
        .position(|line| line.contains("pub mod a;"))
        .unwrap() as u16;
    let click = |app: &mut App, column: u16| {
        app.handle_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row,
            modifiers: KeyModifiers::NONE,
        });
        app.composer
            .take()
            .map(|composer| composer.target().unwrap().label())
    };
    let (left, right) = (app.diff_area.x + 4, app.diff_area.right() - 4);
    assert_eq!(click(&mut app, left).as_deref(), Some("src/lib.rs:1 (old)"));
    assert_eq!(click(&mut app, right).as_deref(), Some("src/lib.rs:1"));
}

#[test]
fn the_cursor_moves_and_the_view_keeps_a_margin() {
    let mut app = app(DiffStyle::Unified);
    render(&mut app, 110, 12);
    let page = usize::from(app.diff_area.height);
    // Headers, code, and comments take the cursor, and the rest is stepped over, such as
    // the binary file's note and the blank row after it.
    let takes: Vec<usize> = app
        .rows
        .rows
        .iter()
        .enumerate()
        .filter(|(_, row)| {
            matches!(
                row,
                Row::File(_)
                    | Row::Card { .. }
                    | Row::Line(_)
                    | Row::Pair(..)
                    | Row::Comment { .. }
            )
        })
        .map(|(index, _)| index)
        .collect();
    assert_eq!(takes[..3], [0, 3, 5]);
    for (step, &cursor) in takes.iter().enumerate().skip(1).take(page) {
        press(&mut app, KeyCode::Char('j'));
        assert_eq!(app.cursor, cursor);
        assert_eq!(
            app.scroll,
            (cursor + 3 + 1).saturating_sub(page),
            "after {step} steps"
        );
    }
    // Back up: the view follows only once the cursor nears the top.
    let scroll = app.scroll;
    press(&mut app, KeyCode::Char('k'));
    assert_eq!(app.scroll, scroll);
    for _ in 0..page {
        press(&mut app, KeyCode::Char('k'));
    }
    assert_eq!((app.cursor, app.scroll), (0, 0));

    // The wheel moves the view and pulls the cursor inside the margin.
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column: 60,
        row: 5,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!((app.scroll, app.cursor), (3, 6));
}

#[test]
fn the_sidebar_follows_the_cursor_to_the_last_file() {
    let mut app = app(DiffStyle::Unified);
    render(&mut app, 110, 30);
    press(&mut app, KeyCode::Char('G'));
    assert_eq!(
        app.selected,
        app.state.files.len() - 1,
        "README.md, which can't reach the top"
    );
    press(&mut app, KeyCode::Char('p'));
    assert_eq!(
        app.cursor,
        app.rows.item_starts[app.state.files.len() - 1],
        "p goes to its header first"
    );
}

#[test]
fn o_moves_the_cursor_between_sides_of_a_split_diff() {
    let mut app = app(DiffStyle::Split);
    render(&mut app, 120, 30);
    press(&mut app, KeyCode::Char('n'));
    while app.target_at(app.cursor, false).is_none() {
        press(&mut app, KeyCode::Char('j'));
    }
    press(&mut app, KeyCode::Char('a'));
    assert_eq!(
        app.composer.take().unwrap().target().unwrap().label(),
        "src/lib.rs:1",
        "new by default"
    );
    press(&mut app, KeyCode::Char('o'));
    press(&mut app, KeyCode::Char('a'));
    assert_eq!(
        app.composer.take().unwrap().target().unwrap().label(),
        "src/lib.rs:1 (old)"
    );

    // The reversed line numbers show the side.
    let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
    terminal.draw(|frame| view::draw(frame, &mut app)).unwrap();
    let y = app.diff_area.y + (app.cursor - app.scroll) as u16;
    let reversed = |x: u16| {
        terminal.backend().buffer()[(x, y)]
            .modifier
            .contains(ratatui::style::Modifier::REVERSED)
    };
    let right = app.diff_area.x + app.diff_area.width.saturating_sub(1) / 2 + 1;
    assert!(reversed(app.diff_area.x) && !reversed(right));
}

#[test]
fn viewed_in_a_walkthrough_follows_the_cursor() {
    let mut app = walkthrough_app();
    render(&mut app, 110, 40);
    // The second stop has two cards for src/lib.rs: staged, then unstaged.
    press(&mut app, KeyCode::Char('n'));
    let second = app
        .rows
        .rows
        .iter()
        .enumerate()
        .skip(app.cursor)
        .filter(|(_, row)| matches!(row, super::rows::Row::Card { file: 1, .. }))
        .nth(1)
        .unwrap()
        .0;
    // Two rows into the card's code.
    while app.cursor < second + 2 {
        press(&mut app, KeyCode::Char('j'));
    }
    press(&mut app, KeyCode::Char('v'));
    let screen = render(&mut app, 110, 40);
    assert!(screen.contains("▾ src/lib.rs · staged") && screen.contains("▸ src/lib.rs · unstaged"));
    assert!(
        matches!(
            app.rows.rows[app.cursor],
            super::rows::Row::Card { viewed: true, .. }
        ),
        "the cursor rests on the collapsed card"
    );
}

#[test]
fn a_context_line_on_the_old_side_keeps_its_old_number() {
    let mut app = app(DiffStyle::Split);
    let screen = render(&mut app, 120, 40);
    // `let a = 1;` is line 40 before the change and 41 after it.
    let row = screen
        .lines()
        .position(|line| line.contains("let a = 1;"))
        .unwrap() as u16;
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: app.diff_area.x + 4,
        row,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(
        app.composer.unwrap().target().unwrap().label(),
        "src/main.rs:40 (old)"
    );
}

#[test]
fn clicks_stay_in_an_open_popup() {
    let mut app = app(DiffStyle::Unified);
    let screen = render(&mut app, 110, 30);
    let row = screen
        .lines()
        .position(|line| line.contains("pub mod a;"))
        .unwrap() as u16;
    let click = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 60,
        row,
        modifiers: KeyModifiers::NONE,
    };
    app.show_help = true;
    app.handle_mouse(click);
    assert!(app.composer.is_none(), "the help popup takes the click");
    app.show_help = false;
    app.handle_mouse(click);
    let draft = app.composer.as_ref().unwrap().target().unwrap().clone();
    app.handle_mouse(MouseEvent {
        row: row + 1,
        ..click
    });
    assert_eq!(
        *app.composer.unwrap().target().unwrap(),
        draft,
        "an open question keeps its draft"
    );
}

#[test]
fn a_long_label_is_cut_with_room_before_the_style() {
    let mut app = app(DiffStyle::Split);
    app.label = format!("PR #15: {}", "word ".repeat(30));
    let screen = render(&mut app, 80, 10);
    let top = screen.lines().next().unwrap();
    assert!(top.contains("… split"), "{top}");
}

#[test]
fn whole_file_marks_of_a_pull_request_wait_for_github() {
    use rexview_core::repo::pull_request::PullRequest;
    use rexview_core::source::PullRequestRef;
    let mut app = walkthrough_app();
    press(&mut app, KeyCode::Char('w'));
    press(&mut app, KeyCode::Char('v'));
    assert!(
        app.viewed_sync.is_empty(),
        "a local review has nothing to sync"
    );

    let mut app = walkthrough_app();
    app.state.pull_request = Some(PullRequest {
        reference: PullRequestRef {
            owner: "o".into(),
            repo: "r".into(),
            number: 7,
        },
        title: "T".into(),
        description: None,
        head_sha: "abc".into(),
        author: None,
        node_id: "PR_7".into(),
        viewed: None,
        comments: Vec::new(),
    });
    render(&mut app, 110, 40);
    // The second stop holds both hunks of src/lib.rs, staged and unstaged. Marking the
    // staged card, then the unstaged one, marks the whole file.
    press(&mut app, KeyCode::Char('n'));
    let card = |app: &App, viewed: bool| {
        (app.cursor..app.rows.rows.len())
            .find(|&row| {
                matches!(app.rows.rows[row], super::rows::Row::Card { file: 1, viewed: shown, .. } if shown == viewed)
            })
            .unwrap()
    };
    app.cursor = card(&app, false);
    press(&mut app, KeyCode::Char('v'));
    assert!(app.viewed_sync.is_empty(), "one card isn't the whole file");
    app.cursor = card(&app, false);
    press(&mut app, KeyCode::Char('v'));
    let change = app.viewed_sync.pop().unwrap();
    assert_eq!((change.path.as_str(), change.viewed), ("src/lib.rs", true));

    // GitHub refuses, so the file goes back to its one marked card.
    app.restore_viewed(
        "src/lib.rs",
        &change.before,
        "Resource not accessible".into(),
    );
    assert!(
        !app.marks.files[1] && app.viewed_sync.is_empty(),
        "undoing isn't sent back"
    );
    let cards: Vec<bool> = app
        .rows
        .rows
        .iter()
        .filter_map(|row| match row {
            super::rows::Row::Card {
                file: 1, viewed, ..
            } => Some(*viewed),
            _ => None,
        })
        .collect();
    assert_eq!(cards, [true, false], "the staged card stays marked");
    assert_eq!(
        app.viewed_error.as_deref(),
        Some("Could not sync Viewed for src/lib.rs with GitHub: Resource not accessible")
    );
}

/// Moves the cursor to `row` with the keys, so the selection follows it.
fn move_to(app: &mut App, row: usize) {
    while app.cursor < row {
        press(app, KeyCode::Char('j'));
    }
    while app.cursor > row {
        press(app, KeyCode::Char('k'));
    }
}

fn pull_request_app(comments: Vec<rexview_core::repo::pull_request::ReviewComment>) -> App {
    use rexview_core::repo::pull_request::PullRequest;
    use rexview_core::source::PullRequestRef;
    let mut state = review();
    state.pull_request = Some(PullRequest {
        reference: PullRequestRef {
            owner: "o".into(),
            repo: "r".into(),
            number: 7,
        },
        title: "T".into(),
        description: None,
        head_sha: "abc".into(),
        author: None,
        node_id: "PR_7".into(),
        viewed: None,
        comments,
    });
    let mut app = App::new(
        state,
        "PR #7".into(),
        DiffStyle::Unified,
        Keymap::default(),
        Mode::Dark,
        None,
        Viewed::in_memory(),
    );
    app.agent = "claude".into();
    app
}

fn review_comment(
    id: u64,
    reply: Option<u64>,
    author: &str,
    body: &str,
) -> rexview_core::repo::pull_request::ReviewComment {
    rexview_core::repo::pull_request::ReviewComment {
        id,
        in_reply_to: reply,
        author: author.into(),
        body: body.into(),
        path: "src/main.rs".into(),
        line: 2,
        old_side: false,
        start_line: None,
    }
}

#[test]
fn review_threads_show_under_their_line() {
    let mut app = pull_request_app(vec![
        review_comment(1, None, "alice", "Why louder?\nIt was fine."),
        review_comment(2, Some(1), "bob", "Users asked."),
    ]);
    let screen = render(&mut app, 110, 40);
    let lines: Vec<&str> = screen.lines().collect();
    let hello = lines
        .iter()
        .position(|line| line.contains("println!(\"hello\")"))
        .unwrap();
    let card: Vec<&str> = lines[hello + 1..hello + 7]
        .iter()
        .map(|line| {
            line.trim_end_matches(['"', ' '])
                .trim_start_matches(['"', ' ', '│'])
        })
        .collect();
    assert_eq!(
        card,
        [
            "┃ alice",
            "┃ Why louder?",
            "┃ It was fine.",
            "",
            "┃ bob",
            "┃ Users asked."
        ],
        "{screen}"
    );
}

#[test]
fn drafts_are_written_edited_asked_about_and_deleted() {
    let mut app = pull_request_app(Vec::new());
    render(&mut app, 110, 40);
    let hello = app
        .rows
        .rows
        .iter()
        .position(
            |row| matches!(row, super::rows::Row::Line(code) if code.line.text.contains("hello")),
        )
        .unwrap();
    move_to(&mut app, hello);
    press(&mut app, KeyCode::Char('c'));
    assert_eq!(
        app.composer.as_ref().unwrap().title,
        "Comment on src/main.rs:2"
    );
    for character in "Why louder?".chars() {
        press(&mut app, KeyCode::Char(character));
    }
    press(&mut app, KeyCode::Enter);
    let screen = render(&mut app, 110, 40);
    assert!(
        screen.contains("┃ Git user · draft") && screen.contains("┃ Why louder?"),
        "{screen}"
    );
    assert_eq!(app.drafts.drafts[0].line, 2);

    // On the draft, e edits it with its text.
    move_to(&mut app, hello + 1);
    press(&mut app, KeyCode::Char('e'));
    assert_eq!(app.composer.as_ref().unwrap().text, "Why louder?");
    for character in " Users?".chars() {
        press(&mut app, KeyCode::Char(character));
    }
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.drafts.drafts[0].body, "Why louder? Users?");

    // a asks the agent the draft as it is, and the answer goes under the draft.
    app.agent = "claude".into();
    press(&mut app, KeyCode::Char('a'));
    assert!(app.composer.is_none() && !app.to_ask.is_empty());
    assert_eq!(app.answers[0].question, "Why louder? Users?");
    assert_eq!(app.answers[0].draft, Some(app.drafts.drafts[0].id));
    let id = app.answers[0].id;
    app.answer(id, Ok("Users asked for it.".into()));
    let screen = render(&mut app, 110, 40);
    let lines: Vec<&str> = screen.lines().collect();
    let draft = lines
        .iter()
        .position(|line| line.contains("· draft"))
        .unwrap();
    assert!(
        lines[draft + 1].contains("┃ Why louder? Users?"),
        "{screen}"
    );
    assert!(lines[draft + 2].contains("┃ ◆ claude"), "{screen}");
    assert!(
        lines[draft + 3].contains("┃ Users asked for it."),
        "{screen}"
    );

    // The answer goes with its draft.
    press(&mut app, KeyCode::Char('d'));
    assert!(app.drafts.drafts.is_empty() && app.answers.is_empty());
    let screen = render(&mut app, 110, 40);
    assert!(!screen.contains("· draft") && !screen.contains("Users asked"));
}

fn draft(path: &str, line: u32, text: Option<&str>, body: &str) -> super::comments::Draft {
    super::comments::Draft {
        id: 0,
        path: path.into(),
        line,
        old_side: false,
        start_line: None,
        start_old_side: false,
        text: text.map(str::to_owned),
        body: body.into(),
        section: None,
    }
}

#[test]
fn drafts_off_their_line_or_file_stay_within_reach() {
    let mut app = pull_request_app(Vec::new());
    let mut drafts = super::comments::Drafts::in_memory();
    // Line 2 of src/main.rs is `println!("hello");` now, so the first draft still fits
    // and the second was written on code that has moved.
    drafts.add(draft(
        "src/main.rs",
        2,
        Some("    println!(\"hello\");"),
        "Fits",
    ));
    drafts.add(draft(
        "src/main.rs",
        2,
        Some("    println!(\"hi\");"),
        "Moved",
    ));
    drafts.add(draft("gone.rs", 3, None, "File left"));
    app.set_drafts(drafts);
    let screen = render(&mut app, 110, 40);
    let lines: Vec<&str> = screen.lines().collect();
    let hello = lines
        .iter()
        .position(|line| line.contains("+    println!(\"hello\")"))
        .unwrap();
    assert!(
        lines[hello + 1].contains("· draft") && lines[hello + 2].contains("┃ Fits"),
        "{screen}"
    );
    let header = lines
        .iter()
        .position(|line| line.contains("▾ src/main.rs"))
        .unwrap();
    assert!(
        lines[header + 1].contains("· draft  (outdated)") && lines[header + 2].contains("┃ Moved"),
        "{screen}"
    );
    assert!(
        lines[1].contains("· draft  (outdated, gone.rs:3)") && lines[2].contains("┃ File left"),
        "{screen}"
    );

    // An outdated draft can't be asked about, since its line is gone, but it can go.
    move_to(&mut app, 0);
    assert!(matches!(app.rows.rows[0], super::rows::Row::Comment { .. }));
    press(&mut app, KeyCode::Char('a'));
    assert!(app.to_ask.is_empty(), "nothing to ask about");
    press(&mut app, KeyCode::Char('d'));
    assert_eq!(app.drafts.drafts.len(), 2);
}

#[test]
fn a_viewed_file_hides_its_drafts_without_calling_them_outdated() {
    let mut app = pull_request_app(Vec::new());
    let mut drafts = super::comments::Drafts::in_memory();
    drafts.add(draft(
        "src/main.rs",
        2,
        Some("    println!(\"hello\");"),
        "Fits",
    ));
    drafts.add(draft("src/main.rs", 900, None, "Gone"));
    app.set_drafts(drafts);
    render(&mut app, 110, 40);
    let header = app
        .rows
        .rows
        .iter()
        .position(|row| matches!(row, super::rows::Row::File(2)))
        .unwrap();
    move_to(&mut app, header);
    press(&mut app, KeyCode::Char('v'));
    let screen = render(&mut app, 110, 40);
    assert!(screen.contains("▸ src/main.rs"), "{screen}");
    assert!(
        !screen.contains("Fits"),
        "a draft that fits hides with its file:\n{screen}"
    );
    assert!(
        screen.contains("· draft  (outdated)") && screen.contains("┃ Gone"),
        "one whose line is gone still shows"
    );
}

#[test]
fn the_draft_file_follows_no_link_made_first() {
    let victim = tempfile::NamedTempFile::new().unwrap();
    let guess = std::env::temp_dir().join(format!("rexview-draft-{}.md", std::process::id()));
    let _ = std::fs::remove_file(&guess);
    std::os::unix::fs::symlink(victim.path(), &guess).unwrap();
    let file = super::draft_file("Why?").unwrap();
    assert_ne!(file.path(), guess);
    assert_eq!(std::fs::read_to_string(file.path()).unwrap(), "Why?");
    assert_eq!(
        std::fs::read_to_string(victim.path()).unwrap(),
        "",
        "the linked file is untouched"
    );
    std::fs::remove_file(guess).unwrap();
}

#[test]
fn a_range_of_lines_takes_one_comment_within_its_hunk() {
    let mut app = pull_request_app(Vec::new());
    render(&mut app, 110, 40);
    let hello = app
        .rows
        .rows
        .iter()
        .position(
            |row| matches!(row, super::rows::Row::Line(code) if code.line.text.contains("hello")),
        )
        .unwrap();
    move_to(&mut app, hello);
    press(&mut app, KeyCode::Char('V'));
    press(&mut app, KeyCode::Char('j'));
    press(&mut app, KeyCode::Char('c'));
    assert_eq!(
        app.composer.as_ref().unwrap().title,
        "Comment on src/main.rs:2-3"
    );
    assert!(
        app.selection.is_none(),
        "writing the comment ends the selection"
    );
    for character in "Both lines".chars() {
        press(&mut app, KeyCode::Char(character));
    }
    press(&mut app, KeyCode::Enter);
    let draft = &app.drafts.drafts[0];
    assert_eq!((draft.start_line, draft.line), (Some(2), 3));
    assert_eq!(draft.label(), "src/main.rs:2-3");

    // The selection stops at the hunk's last line, and Esc lets it go.
    move_to(&mut app, hello);
    press(&mut app, KeyCode::Char('V'));
    for _ in 0..20 {
        press(&mut app, KeyCode::Char('j'));
    }
    let last = app.cursor;
    assert!(
        matches!(app.rows.rows[last], super::rows::Row::Line(_)),
        "on code"
    );
    assert!(
        app.rows
            .hunk_starts
            .iter()
            .all(|&start| start <= hello || start > last)
    );
    press(&mut app, KeyCode::Esc);
    assert!(app.selection.is_none());
}

#[test]
fn a_review_is_chosen_and_sends_the_drafts_that_fit() {
    use rexview_core::repo::pull_request::ReviewEvent;
    let mut app = pull_request_app(Vec::new());
    let mut drafts = super::comments::Drafts::in_memory();
    drafts.add(draft(
        "src/main.rs",
        2,
        Some("    println!(\"hello\");"),
        "Fits",
    ));
    drafts.add(draft("src/main.rs", 900, None, "Gone"));
    app.set_drafts(drafts);
    render(&mut app, 110, 40);
    press(&mut app, KeyCode::Char('S'));
    let screen = render(&mut app, 110, 40);
    assert!(
        screen.contains("Submit a review with 1 comment") && screen.contains("r Request changes"),
        "{screen}"
    );
    press(&mut app, KeyCode::Char('r'));
    assert!(app.chooser.is_none());
    // The summary may be empty.
    press(&mut app, KeyCode::Enter);
    assert_eq!(
        app.send,
        Some(super::app::Send::Review {
            event: ReviewEvent::RequestChanges,
            body: String::new(),
            drafts: vec![1]
        })
    );

    // GitHub took it: the sent draft goes, the outdated one stays, and a refresh comes.
    let send = app.send.take().unwrap();
    let sent = vec![app.drafts.get(1).unwrap().clone()];
    app.sent(send, &sent);
    assert_eq!(app.drafts.drafts.len(), 1);
    assert!(app.refresh);
    assert_eq!(
        app.notice.as_deref(),
        Some("Review submitted. 1 draft wasn't sent.")
    );
}

#[test]
fn one_draft_goes_out_as_a_comment_now() {
    let mut app = pull_request_app(Vec::new());
    let mut drafts = super::comments::Drafts::in_memory();
    drafts.add(draft(
        "src/main.rs",
        2,
        Some("    println!(\"hello\");"),
        "Now",
    ));
    drafts.add(draft("src/main.rs", 900, None, "Gone"));
    app.set_drafts(drafts);
    render(&mut app, 110, 40);
    let card = |app: &App, id: u64| {
        app.rows
            .rows
            .iter()
            .position(|row| matches!(row, super::rows::Row::Comment { reference: super::comments::CommentRef::Draft(at), .. } if *at == id))
            .unwrap()
    };
    let outdated = card(&app, 2);
    move_to(&mut app, outdated);
    press(&mut app, KeyCode::Char('P'));
    assert!(app.send.is_none(), "an outdated draft can't go");
    let fits = card(&app, 1);
    move_to(&mut app, fits);
    press(&mut app, KeyCode::Char('P'));
    assert_eq!(app.send, Some(super::app::Send::Comment(1)));
}

#[test]
fn a_draft_changed_while_it_is_sent_stays() {
    let mut app = pull_request_app(Vec::new());
    let mut drafts = super::comments::Drafts::in_memory();
    drafts.add(draft(
        "src/main.rs",
        2,
        Some("    println!(\"hello\");"),
        "First",
    ));
    drafts.add(draft("src/main.rs", 3, Some("    run();"), "Second"));
    app.set_drafts(drafts);
    let sent = app.drafts.drafts.clone();
    // One is edited, and the other deleted and written anew under its id.
    app.drafts.edit(1, "Edited".into());
    app.drafts.remove(2);
    app.drafts
        .add(draft("src/main.rs", 3, Some("    run();"), "New"));
    assert_eq!(
        app.drafts.get(2).map(|draft| draft.body.as_str()),
        Some("New")
    );
    let review = super::app::Send::Review {
        event: rexview_core::repo::pull_request::ReviewEvent::Comment,
        body: String::new(),
        drafts: vec![1, 2],
    };
    app.sent(review, &sent);
    let bodies: Vec<&str> = app
        .drafts
        .drafts
        .iter()
        .map(|draft| draft.body.as_str())
        .collect();
    assert_eq!(bodies, ["Edited", "New"]);
}

#[test]
fn a_selection_goes_when_the_cursor_jumps_out_of_its_hunk() {
    let mut app = pull_request_app(Vec::new());
    render(&mut app, 110, 40);
    let hello = app
        .rows
        .rows
        .iter()
        .position(
            |row| matches!(row, super::rows::Row::Line(code) if code.line.text.contains("hello")),
        )
        .unwrap();
    move_to(&mut app, hello);
    press(&mut app, KeyCode::Char('V'));
    press(&mut app, KeyCode::Char(']'));
    assert!(app.selection.is_none());
    press(&mut app, KeyCode::Char('j'));
    press(&mut app, KeyCode::Char('c'));
    let title = &app.composer.as_ref().unwrap().title;
    assert!(!title.contains('-'), "{title}");
}

#[test]
fn a_range_whose_first_line_left_its_hunk_is_not_sent() {
    let mut app = pull_request_app(Vec::new());
    let mut drafts = super::comments::Drafts::in_memory();
    let range = |start: u32, body: &str| super::comments::Draft {
        start_line: Some(start),
        ..draft("src/main.rs", 3, Some("    run();"), body)
    };
    drafts.add(range(2, "Fits"));
    drafts.add(range(41, "Starts in another hunk"));
    drafts.add(range(30, "Starts on no line"));
    app.set_drafts(drafts);
    render(&mut app, 110, 40);
    press(&mut app, KeyCode::Char('S'));
    let screen = render(&mut app, 110, 40);
    assert!(
        screen.contains("Submit a review with 1 comment"),
        "{screen}"
    );
}

#[test]
fn a_review_github_refused_keeps_its_summary() {
    let mut app = pull_request_app(Vec::new());
    let mut drafts = super::comments::Drafts::in_memory();
    drafts.add(draft(
        "src/main.rs",
        2,
        Some("    println!(\"hello\");"),
        "Fits",
    ));
    app.set_drafts(drafts);
    render(&mut app, 110, 40);
    press(&mut app, KeyCode::Char('S'));
    press(&mut app, KeyCode::Char('c'));
    for character in "Looks off".chars() {
        press(&mut app, KeyCode::Char(character));
    }
    press(&mut app, KeyCode::Enter);
    let send = app.send.take().unwrap();
    app.send_failed(send, "HTTP 502".into());
    press(&mut app, KeyCode::Char('S'));
    press(&mut app, KeyCode::Char('c'));
    assert_eq!(app.composer.as_ref().unwrap().text, "Looks off");
}

#[test]
fn a_selection_steps_over_comment_cards() {
    let mut app = pull_request_app(Vec::new());
    let mut drafts = super::comments::Drafts::in_memory();
    drafts.add(draft(
        "src/main.rs",
        2,
        Some("    println!(\"hello\");"),
        "Noted",
    ));
    app.set_drafts(drafts);
    render(&mut app, 110, 40);
    let line = |app: &App, text: &str| {
        app.rows
            .rows
            .iter()
            .position(
                |row| matches!(row, super::rows::Row::Line(code) if code.line.text.contains(text)),
            )
            .unwrap()
    };
    let (hello, run) = (line(&app, "hello"), line(&app, "run();"));
    assert!(run > hello + 1, "a card sits between them");
    move_to(&mut app, hello);
    press(&mut app, KeyCode::Char('V'));
    press(&mut app, KeyCode::Char('j'));
    assert_eq!(app.cursor, run);
    press(&mut app, KeyCode::Char('k'));
    assert_eq!(app.cursor, hello);
}

#[test]
fn a_range_across_the_sides_of_one_line_number_fits() {
    let mut app = pull_request_app(Vec::new());
    let mut drafts = super::comments::Drafts::in_memory();
    // From the deleted line 2 to the added line 2, written on the added one.
    drafts.add(super::comments::Draft {
        start_line: Some(2),
        start_old_side: true,
        ..draft("src/main.rs", 2, Some("    println!(\"hello\");"), "Both")
    });
    app.set_drafts(drafts);
    render(&mut app, 110, 40);
    press(&mut app, KeyCode::Char('S'));
    let screen = render(&mut app, 110, 40);
    assert!(
        screen.contains("Submit a review with 1 comment"),
        "{screen}"
    );
}

#[test]
fn a_selection_keeps_its_line_through_a_rewrap_and_goes_with_the_view() {
    let mut app = walkthrough_app();
    render(&mut app, 110, 34);
    let hello = |app: &App| {
        app.rows
            .rows
            .iter()
            .position(|row| matches!(row, super::rows::Row::Line(code) if code.line.text.contains("hello")))
            .unwrap()
    };
    let at = hello(&app);
    move_to(&mut app, at);
    press(&mut app, KeyCode::Char('V'));
    render(&mut app, 60, 34);
    assert_eq!(app.selection, Some(hello(&app)));
    press(&mut app, KeyCode::Esc);

    // Switching to the file tree shows other rows.
    let at = hello(&app);
    move_to(&mut app, at);
    press(&mut app, KeyCode::Char('V'));
    press(&mut app, KeyCode::Char('w'));
    assert!(app.selection.is_none());
}

#[test]
fn the_bottom_line_says_when_drafts_cant_be_saved() {
    let directory = tempfile::TempDir::new().unwrap();
    let store = directory.path().join("drafts.json");
    std::fs::write(&store, "{ not json").unwrap();
    let mut app = pull_request_app(Vec::new());
    app.set_drafts(super::comments::Drafts::load(
        Some(store),
        "https://github.com/o/r/pull/7",
    ));
    let screen = render(&mut app, 200, 30);
    assert!(screen.contains("rexview can't read"), "{screen}");
}

#[test]
fn a_range_whose_first_line_left_its_hunk_shows_once_as_outdated() {
    let mut app = pull_request_app(Vec::new());
    let mut drafts = super::comments::Drafts::in_memory();
    drafts.add(super::comments::Draft {
        start_line: Some(41),
        ..draft("src/main.rs", 3, Some("    run();"), "Across hunks")
    });
    app.set_drafts(drafts);
    render(&mut app, 110, 40);
    let cards: Vec<bool> = app
        .rows
        .rows
        .iter()
        .filter_map(|row| match row {
            super::rows::Row::Comment {
                reference: super::comments::CommentRef::Draft(_),
                outdated,
                text,
                ..
            } if text.contains("Across hunks") => Some(*outdated),
            _ => None,
        })
        .collect();
    assert_eq!(cards, [true], "once, as outdated");
    // So P, on the only card, refuses it as S does.
    let card = app
        .rows
        .rows
        .iter()
        .position(|row| matches!(row, super::rows::Row::Comment { text, .. } if text.contains("Across hunks")))
        .unwrap();
    move_to(&mut app, card);
    press(&mut app, KeyCode::Char('P'));
    assert!(app.send.is_none());
}

/// A walkthrough whose second stop has prose taller than a short screen.
fn long_prose_app() -> App {
    let state = review();
    let prose = "A stop with a lot to say. ".repeat(120);
    let input = serde_json::json!({ "chapters": [{ "id": "c", "stops": [
        { "hunkIds": ["src/main.rs:unstaged:h1"], "prose": "Short." },
        { "hunkIds": ["README.md:unstaged:h1"], "prose": prose }
    ] }] });
    let walkthrough = rexview_core::walkthrough::normalize(&input, &state.files).unwrap();
    App::new(
        state,
        "Local changes".into(),
        DiffStyle::Unified,
        Keymap::default(),
        Mode::Dark,
        Some(walkthrough),
        Viewed::in_memory(),
    )
}

#[test]
fn paging_up_crosses_prose_taller_than_the_screen() {
    for key in [KeyCode::PageUp, KeyCode::Char('u')] {
        let mut app = long_prose_app();
        render(&mut app, 110, 12);
        press(&mut app, KeyCode::Char('n'));
        assert!(matches!(app.rows.rows[app.cursor], Row::Card { .. }));
        let card = app.cursor;
        let modifiers = match key {
            KeyCode::Char(_) => KeyModifiers::CONTROL,
            _ => KeyModifiers::NONE,
        };
        app.handle_key(KeyEvent::new(key, modifiers));
        render(&mut app, 110, 12);
        assert!(
            app.cursor < card && app.selected == 0,
            "{key:?} moves to the first stop, not back to row {card}: row {}",
            app.cursor
        );
    }
}

#[test]
fn the_wheel_reads_prose_taller_than_the_screen() {
    let mut app = long_prose_app();
    render(&mut app, 110, 12);
    let second = app.rows.item_starts[1];
    for _ in 0..10 {
        app.handle_mouse(MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: 60,
            row: 5,
            modifiers: KeyModifiers::NONE,
        });
        render(&mut app, 110, 12);
    }
    assert!(
        app.scroll > second + 10,
        "the view moved into the prose, at row {} of a stop starting at {second}",
        app.scroll
    );
    // A key brings the cursor back into view, even one that doesn't move it.
    press(&mut app, KeyCode::Char('z'));
    render(&mut app, 110, 12);
    assert!((app.scroll..app.scroll + usize::from(app.diff_area.height)).contains(&app.cursor));
}

#[test]
fn narrowing_keeps_the_cursor_in_its_stop() {
    let mut app = walkthrough_app();
    render(&mut app, 110, 40);
    press(&mut app, KeyCode::Char('n'));
    assert_eq!(app.selected, 1);
    // The stop's prose wraps to more rows, where the cursor's old offset now lands.
    render(&mut app, 45, 40);
    let (start, end) = (app.rows.item_starts[1], app.rows.item_starts[2]);
    assert_eq!(app.selected, 1);
    assert!(
        (start..end).contains(&app.cursor) && matches!(app.rows.rows[app.cursor], Row::Card { .. }),
        "row {} of the stop's rows {start}..{end}",
        app.cursor
    );
}

#[test]
fn a_folded_card_stays_folded_when_its_file_is_marked_in_the_tree() {
    let mut app = walkthrough_app();
    render(&mut app, 110, 40);
    // The first stop's card, src/main.rs, folds without being viewed.
    press(&mut app, KeyCode::Char('z'));
    assert!(render(&mut app, 110, 40).contains("▸ src/main.rs"));
    press(&mut app, KeyCode::Char('w'));
    for _ in 0..4 {
        if app.selected != 2 {
            press(&mut app, KeyCode::Char('n'));
        }
    }
    assert_eq!(app.state.files[app.selected].path, "src/main.rs");
    press(&mut app, KeyCode::Char('v'));
    press(&mut app, KeyCode::Char('w'));
    let screen = render(&mut app, 110, 40);
    assert!(app.marks.files[2]);
    assert!(screen.contains("▸ src/main.rs"), "{screen}");
}

/// The column of the `[` that starts a header's checkbox on a rendered line.
fn checkbox_column(line: &str) -> u16 {
    let before = &line[..line.find("] Viewed").unwrap()];
    before.chars().count() as u16 - 2
}

#[test]
fn a_refresh_asked_for_while_one_runs_outlives_it() {
    let mut app = app(DiffStyle::Unified);
    app.refresh = true;
    app.reload(review());
    assert!(app.refresh, "the refresh asked for meanwhile still runs");
}

#[test]
fn an_answer_coming_in_above_the_cursor_leaves_it_on_its_line() {
    let mut app = app(DiffStyle::Unified);
    app.agent = "claude".into();
    render(&mut app, 110, 30);
    let row_of = |app: &App, text: &str| {
        app.rows
            .rows
            .iter()
            .position(|row| matches!(row, Row::Line(code) if code.line.text == text))
            .unwrap()
    };
    let row = row_of(&app, "pub mod a;");
    move_to(&mut app, row);
    press(&mut app, KeyCode::Char('a'));
    for character in "why".chars() {
        press(&mut app, KeyCode::Char(character));
    }
    press(&mut app, KeyCode::Enter);
    // Further down the same file, lines are being selected when the answer comes in.
    let row = row_of(&app, "pub mod c;");
    move_to(&mut app, row);
    press(&mut app, KeyCode::Char('V'));
    press(&mut app, KeyCode::Char('k'));
    let (cursor, anchor) = (app.cursor, app.selection.unwrap());
    let id = app.answers[0].id;
    app.answer(id, Ok("one\n\ntwo\n\nthree".into()));
    let grown = 4;
    assert_eq!(app.cursor, cursor + grown);
    assert_eq!(app.selection, Some(anchor + grown), "the selection stays");
    let text = |app: &App, row: usize| app.target_at(row, false).map(|target| target.text);
    assert_eq!(text(&app, app.cursor).as_deref(), Some("pub mod b;"));
    assert_eq!(text(&app, anchor + grown).as_deref(), Some("pub mod c;"));
}

fn move_on(app: &mut App, kind: SectionKind, text: &str) {
    let row = (0..app.rows.rows.len())
        .find(|&row| {
            matches!(&app.rows.rows[row], Row::Line(code) | Row::Pair(_, Some(code)) if code.line.text == text)
                && app.target_at(row, false).is_some_and(|target| {
                    let file = app.state.files.iter().find(|file| file.path == target.path);
                    file.is_some_and(|file| file.sections[target.section].kind == kind)
                })
        })
        .unwrap();
    move_to(app, row);
}

fn ask_on(app: &mut App, kind: SectionKind, text: &str, question: &str) {
    move_on(app, kind, text);
    press(app, KeyCode::Char('a'));
    if app.composer.is_none() {
        return;
    }
    for character in question.chars() {
        press(app, KeyCode::Char(character));
    }
    press(app, KeyCode::Enter);
}

#[test]
fn a_line_in_both_staged_and_unstaged_changes_keeps_a_question_for_each() {
    let mut app = app(DiffStyle::Unified);
    app.agent = "claude".into();
    render(&mut app, 110, 40);
    // `pub mod b;` is line 1 of both sections of src/lib.rs.
    ask_on(&mut app, SectionKind::Unstaged, "pub mod b;", "unstaged");
    ask_on(&mut app, SectionKind::Staged, "pub mod b;", "staged");
    assert_eq!(app.answers.len(), 2, "{:?}", app.notice);
    let screen = render(&mut app, 110, 40);
    let lines: Vec<&str> = screen.lines().collect();
    let under = |code: &str| {
        let at = lines.iter().position(|line| line.contains(code)).unwrap();
        lines[at + 2]
    };
    assert!(under("+pub mod b;").contains("┃ staged"), "{screen}");
    assert!(under("  pub mod b;").contains("┃ unstaged"), "{screen}");
}

#[test]
fn a_click_on_a_line_still_waiting_asks_nothing_new() {
    let mut app = app(DiffStyle::Split);
    app.agent = "claude".into();
    let screen = render(&mut app, 120, 30);
    let row = screen
        .lines()
        .position(|line| line.contains("pub mod a;"))
        .unwrap() as u16;
    let click = |app: &mut App| {
        app.handle_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: app.diff_area.x + 4,
            row,
            modifiers: KeyModifiers::NONE,
        });
    };
    click(&mut app);
    for character in "first".chars() {
        press(&mut app, KeyCode::Char(character));
    }
    press(&mut app, KeyCode::Enter);
    let first = app.answers[0].id;
    click(&mut app);
    assert!(
        app.composer.is_none(),
        "no second question while the first waits"
    );
    assert_eq!(app.notice.as_deref(), Some("Still waiting for claude."));
    assert_eq!(
        app.answers.iter().map(|asked| asked.id).collect::<Vec<_>>(),
        [first]
    );
}

#[test]
fn every_checkbox_sits_at_the_right_end_whatever_the_counts() {
    let mut state = review();
    let added: String = (0..120).map(|n| format!("+line {n}\n")).collect();
    state.files.push(file(
        "big.rs",
        FileStatus::Untracked,
        vec![section(
            "big.rs:unstaged",
            SectionKind::Unstaged,
            &format!("@@ -0,0 +1,120 @@\n{added}"),
        )],
    ));
    let mut app = App::new(
        state,
        "Local changes".into(),
        DiffStyle::Unified,
        Keymap::default(),
        Mode::Dark,
        None,
        Viewed::in_memory(),
    );
    let screen = render(&mut app, 110, 30);
    let header = screen
        .lines()
        .find(|line| line.contains("│▾ big.rs"))
        .unwrap();
    assert!(header.ends_with("+120 -0  [ ] Viewed\""), "{header}");
}

#[test]
fn a_resize_leaves_the_cursor_on_its_line_below_an_answer() {
    for (mut app, widths) in [
        (app(DiffStyle::Unified), [70, 150, 110]),
        (walkthrough_app(), [60, 200, 110]),
    ] {
        app.agent = "claude".into();
        render(&mut app, 110, 40);
        ask_on(&mut app, SectionKind::Staged, "pub mod a;", "why");
        let id = app.answers[0].id;
        app.answer(id, Ok("word ".repeat(60)));
        move_on(&mut app, SectionKind::Unstaged, "pub mod c;");
        let text = |app: &App| app.target_at(app.cursor, false).map(|target| target.text);
        for width in widths {
            render(&mut app, width, 40);
            assert_eq!(text(&app).as_deref(), Some("pub mod c;"), "at {width}");
        }
    }
}

#[test]
fn an_answer_coming_in_behind_the_walkthrough_leaves_the_trees_cursor_on_its_line() {
    let mut app = walkthrough_app();
    app.agent = "claude".into();
    render(&mut app, 110, 40);
    press(&mut app, KeyCode::Char('w'));
    ask_on(&mut app, SectionKind::Staged, "pub mod a;", "why");
    move_on(&mut app, SectionKind::Unstaged, "pub mod c;");
    press(&mut app, KeyCode::Char('w'));
    let id = app.answers[0].id;
    app.answer(id, Ok("one\n\ntwo\n\nthree".into()));
    let screen = render(&mut app, 110, 40);
    assert!(
        screen.contains("┃ why") && screen.contains("┃ three"),
        "{screen}"
    );
    press(&mut app, KeyCode::Char('w'));
    let text = app.target_at(app.cursor, false).map(|target| target.text);
    assert_eq!(text.as_deref(), Some("pub mod c;"));
}

#[test]
fn a_goes_to_the_answer_in_the_walkthrough_or_in_the_tree_when_a_fold_hides_it() {
    let mut app = walkthrough_app();
    app.agent = "claude".into();
    render(&mut app, 110, 40);
    ask_on(&mut app, SectionKind::Staged, "pub mod a;", "why");
    let id = app.answers[0].id;
    app.answer(id, Ok("because".into()));
    let on_answer = |app: &App| {
        matches!(
            app.rows.rows[app.cursor],
            Row::Comment { reference: super::comments::CommentRef::Answer(at), .. } if at == id
        )
    };
    press(&mut app, KeyCode::Char('g'));
    press(&mut app, KeyCode::Char('A'));
    assert!(app.view == super::app::View::Walkthrough && on_answer(&app));
    press(&mut app, KeyCode::Char('z'));
    press(&mut app, KeyCode::Char('g'));
    press(&mut app, KeyCode::Char('A'));
    assert!(app.view == super::app::View::Tree && on_answer(&app));
}

#[test]
fn an_answers_markdown_shows_without_its_marks() {
    let mut app = app(DiffStyle::Unified);
    app.agent = "claude".into();
    render(&mut app, 110, 30);
    ask_on(&mut app, SectionKind::Staged, "pub mod a;", "why");
    let id = app.answers[0].id;
    app.answer(
        id,
        Ok("Use `run()` and **care**.\n```\nlet x = `y`;\n```".into()),
    );
    let mut terminal = Terminal::new(TestBackend::new(110, 30)).unwrap();
    terminal.draw(|frame| view::draw(frame, &mut app)).unwrap();
    let buffer = terminal.backend().buffer();
    let find = |needle: &str| locate(buffer, needle);
    let (x, y) = find("Use run() and care.");
    let at = |offset: u16| &buffer[(x + offset, y)];
    assert_eq!(
        at(0).fg,
        ratatui::style::Color::Reset,
        "the answer's own color"
    );
    assert_eq!(at(4).fg, ratatui::style::Color::Cyan, "code");
    assert!(
        at(14).modifier.contains(ratatui::style::Modifier::BOLD),
        "bold"
    );
    let (x, y) = find("  let x = `y`;");
    assert_eq!(
        buffer[(x + 2, y)].fg,
        ratatui::style::Color::Cyan,
        "code block"
    );
}

fn locate(buffer: &ratatui::buffer::Buffer, needle: &str) -> (u16, u16) {
    (0..buffer.area.height)
        .find_map(|y| {
            let line: String = (0..buffer.area.width)
                .map(|x| buffer[(x, y)].symbol())
                .collect();
            line.find(needle)
                .map(|at| (line[..at].chars().count() as u16, y))
        })
        .unwrap_or_else(|| panic!("{needle} isn't on screen"))
}

#[test]
fn a_local_review_takes_comments_and_sends_them_to_an_agent() {
    let mut app = in_rex(app(DiffStyle::Unified));
    render(&mut app, 110, 40);
    let comment = |app: &mut App, kind: SectionKind, line: &str, body: &str| {
        move_on(app, kind, line);
        press(app, KeyCode::Char('c'));
        assert!(
            app.composer.is_some(),
            "c writes a comment on a local review"
        );
        for character in body.chars() {
            press(app, KeyCode::Char(character));
        }
        press(app, KeyCode::Enter);
    };
    comment(
        &mut app,
        SectionKind::Unstaged,
        "    println!(\"hello\");",
        "Why louder?",
    );
    comment(&mut app, SectionKind::Staged, "pub mod b;", "Keep a?");
    assert!(render(&mut app, 110, 40).contains("┃ Why louder?"));

    let card = app
        .rows
        .rows
        .iter()
        .position(|row| {
            matches!(
                row,
                Row::Comment {
                    reference: super::comments::CommentRef::Draft(_),
                    ..
                }
            )
        })
        .unwrap();
    move_to(&mut app, card);
    press(&mut app, KeyCode::Char('P'));
    assert_eq!(
        app.notice.as_deref(),
        Some("Comments go to GitHub only on a pull request. m sends them to the agent.")
    );
    press(&mut app, KeyCode::Char('S'));
    assert_eq!(
        app.notice.as_deref(),
        Some("Reviews are for pull requests.")
    );

    press(&mut app, KeyCode::Char('m'));
    assert_eq!(app.to_send.as_ref().unwrap().count, 2);
    let expected = "# Address these Review Comments

1. **src/lib.rs** (New line 1)

   ```diff
   @@ -1 +1 @@
   -   1 | pub mod a;
   +   1 | pub mod b;
   ```

   Keep a?

2. **src/main.rs** (New line 2)

   ```diff
   @@ -1,4 +1,4 @@
     1/1 | fn main() {
   -   2 |     println!(\"hi\");
   +   2 |     println!(\"hello\");
   +   3 |     run();
     3/4 | }
     4/5 | 
   ```

   Why louder?";
    assert_eq!(sent(&app), expected);

    app.to_send = None;
    app.comments_prefix = Some(String::new());
    press(&mut app, KeyCode::Char('m'));
    assert!(sent(&app).starts_with("1. **src/lib.rs**"));
}

/// The app as Rex runs it, which sends comments to an agent.
fn in_rex(mut app: App) -> App {
    app.in_rex = Some(super::app::InRex {
        own: "block:own".into(),
        from: None,
    });
    app
}

fn sent(app: &App) -> String {
    app.to_send.as_ref().expect("comments to send").text.clone()
}

#[test]
fn sending_without_comments_says_so() {
    let mut app = in_rex(app(DiffStyle::Unified));
    render(&mut app, 110, 30);
    press(&mut app, KeyCode::Char('m'));
    assert!(app.to_send.is_none());
    assert_eq!(app.notice.as_deref(), Some("No comments to send."));
}

#[test]
fn comments_go_nowhere_outside_rex() {
    let mut app = app(DiffStyle::Unified);
    render(&mut app, 110, 40);
    move_on(&mut app, SectionKind::Staged, "pub mod b;");
    press(&mut app, KeyCode::Char('c'));
    press(&mut app, KeyCode::Char('x'));
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Char('m'));
    assert!(app.to_send.is_none());
    assert_eq!(
        app.notice.as_deref(),
        Some("Comments go to an agent in Rex.")
    );
}

#[test]
fn a_comment_keeps_to_its_section_when_both_have_its_line() {
    let mut app = in_rex(app(DiffStyle::Unified));
    render(&mut app, 110, 40);
    // `pub mod b;` is line 1 of both sections of src/lib.rs.
    move_on(&mut app, SectionKind::Unstaged, "pub mod b;");
    press(&mut app, KeyCode::Char('c'));
    for character in "unstaged".chars() {
        press(&mut app, KeyCode::Char(character));
    }
    press(&mut app, KeyCode::Enter);
    let screen = render(&mut app, 110, 40);
    let lines: Vec<&str> = screen.lines().collect();
    let under = |code: &str| {
        let at = lines.iter().position(|line| line.contains(code)).unwrap();
        lines[at + 2]
    };
    assert!(under("  pub mod b;").contains("┃ unstaged"), "{screen}");
    assert!(!under("+pub mod b;").contains("draft"), "{screen}");
    press(&mut app, KeyCode::Char('m'));
    let copied = sent(&app);
    assert!(
        copied.contains("   @@ -1 +1,2 @@\n     1/1 | pub mod b;\n   +   2 | pub mod c;"),
        "{copied}"
    );
}

#[test]
fn a_sent_line_leaves_out_its_carriage_return() {
    let state = ReviewState {
        pull_request: None,
        root: PathBuf::from("/work"),
        files: vec![file(
            "dos.txt",
            FileStatus::Modified,
            vec![section(
                "dos.txt:unstaged",
                SectionKind::Unstaged,
                "@@ -1 +1 @@\n-a\r\n+b\r\n",
            )],
        )],
    };
    let mut app = in_rex(App::new(
        state,
        "Local changes".into(),
        DiffStyle::Unified,
        Keymap::default(),
        Mode::Dark,
        None,
        Viewed::in_memory(),
    ));
    render(&mut app, 110, 30);
    let row = app
        .rows
        .rows
        .iter()
        .position(|row| matches!(row, Row::Line(code) if code.line.text.starts_with('b')))
        .unwrap();
    move_to(&mut app, row);
    press(&mut app, KeyCode::Char('c'));
    press(&mut app, KeyCode::Char('x'));
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Char('m'));
    let copied = sent(&app);
    assert!(!copied.contains('\r'), "{copied:?}");
}

#[test]
fn comments_to_send_outlive_a_refresh_that_lands_with_them() {
    let mut app = in_rex(app(DiffStyle::Unified));
    render(&mut app, 110, 40);
    move_on(&mut app, SectionKind::Staged, "pub mod b;");
    press(&mut app, KeyCode::Char('c'));
    press(&mut app, KeyCode::Char('x'));
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Char('m'));
    app.reload(review());
    assert!(app.to_send.is_some());
}

#[test]
fn asking_about_a_local_comment_sends_its_own_section() {
    let mut app = app(DiffStyle::Unified);
    app.agent = "claude".into();
    render(&mut app, 110, 40);
    move_on(&mut app, SectionKind::Unstaged, "pub mod b;");
    press(&mut app, KeyCode::Char('c'));
    press(&mut app, KeyCode::Char('x'));
    press(&mut app, KeyCode::Enter);
    let card = app
        .rows
        .rows
        .iter()
        .position(|row| matches!(row, Row::Comment { .. }))
        .unwrap();
    move_to(&mut app, card);
    press(&mut app, KeyCode::Char('a'));
    let target = &app.answers.last().unwrap().target;
    assert_eq!(
        app.state.files[1].sections[target.section].kind,
        SectionKind::Unstaged
    );
}

#[test]
fn a_sent_comment_whose_line_changed_leaves_out_the_new_code() {
    let mut app = in_rex(app(DiffStyle::Unified));
    render(&mut app, 110, 40);
    move_on(&mut app, SectionKind::Unstaged, "pub mod c;");
    press(&mut app, KeyCode::Char('c'));
    press(&mut app, KeyCode::Char('x'));
    press(&mut app, KeyCode::Enter);
    let mut changed = review();
    changed.files[1].sections[1].patch = "@@ -1 +1,2 @@\n pub mod b;\n+pub mod z;\n".into();
    app.reload(changed);
    press(&mut app, KeyCode::Char('m'));
    let copied = sent(&app);
    assert!(!copied.contains("+   2 | pub mod z;"), "{copied}");
}

#[test]
fn a_card_in_split_style_shows_in_its_lines_half() {
    let mut app = app(DiffStyle::Split);
    app.agent = "claude".into();
    let width = 110;
    render(&mut app, width, 40);
    let comment = |app: &mut App, body: &str| {
        press(app, KeyCode::Char('c'));
        for character in body.chars() {
            press(app, KeyCode::Char(character));
        }
        press(app, KeyCode::Enter);
    };
    move_on(&mut app, SectionKind::Staged, "pub mod b;");
    comment(&mut app, "new side");
    app.cursor_old = true;
    comment(&mut app, "old side");
    ask_on(
        &mut app,
        SectionKind::Staged,
        "pub mod b;",
        "a question long enough that it wraps to the half of the diff it is in",
    );
    let screen = render(&mut app, width, 40);
    let row = |text: &str| screen.lines().find(|line| line.contains(text)).unwrap();
    let column = |line: &str, mark: char| line.chars().position(|c| c == mark).unwrap();
    let last = |line: &str, mark: char| {
        line.chars().count() - 1 - line.chars().rev().position(|c| c == mark).unwrap()
    };
    let divider = last(row("-pub mod a;"), '│');
    let both = row("new side");
    let at = |text: &str| both.find(text).map(|byte| both[..byte].chars().count());
    assert!(
        at("old side") < Some(divider) && at("new side") > Some(divider),
        "{screen}"
    );
    let rest = row("┃ is in");
    assert!(
        column(rest, '┃') < divider && last(rest, '│') == divider,
        "{screen}"
    );

    // On cards side by side, the cursor is on its side's card.
    let beside = app
        .rows
        .rows
        .iter()
        .position(|row| matches!(row, Row::Beside(_)))
        .unwrap();
    move_to(&mut app, beside);
    app.cursor_old = false;
    let screen = render(&mut app, width, 40);
    let both = screen
        .lines()
        .find(|line| line.contains("· draft"))
        .unwrap();
    assert_eq!(column(both, '▌'), divider + 1, "{screen}");
    press(&mut app, KeyCode::Char('o'));
    press(&mut app, KeyCode::Char('d'));
    let screen = render(&mut app, width, 40);
    assert!(
        screen.contains("new side") && !screen.contains("old side"),
        "{screen}"
    );
}

#[test]
fn an_answer_beside_a_longer_draft_keeps_the_cursor_on_its_line() {
    let mut app = app(DiffStyle::Split);
    app.agent = "claude".into();
    render(&mut app, 110, 40);
    move_on(&mut app, SectionKind::Staged, "pub mod b;");
    ask_on(&mut app, SectionKind::Staged, "pub mod b;", "why");
    // Three comments on the old side are longer than the answer's two lines, until the
    // answer comes.
    for body in ["one", "two", "three"] {
        move_on(&mut app, SectionKind::Staged, "pub mod b;");
        app.cursor_old = true;
        press(&mut app, KeyCode::Char('c'));
        for character in body.chars() {
            press(&mut app, KeyCode::Char(character));
        }
        press(&mut app, KeyCode::Enter);
    }
    move_on(&mut app, SectionKind::Unstaged, "pub mod c;");
    let id = app.answers[0].id;
    app.answer(id, Ok("word ".repeat(80)));
    assert_eq!(
        app.target_at(app.cursor, false).map(|target| target.text),
        Some("pub mod c;".to_owned()),
        "{}",
        render(&mut app, 110, 40)
    );
}

#[test]
fn text_is_written_under_its_line_in_its_half() {
    let mut app = app(DiffStyle::Split);
    app.author = "Jong".into();
    let mut terminal = Terminal::new(TestBackend::new(110, 40)).unwrap();
    terminal.draw(|frame| view::draw(frame, &mut app)).unwrap();
    move_on(&mut app, SectionKind::Staged, "pub mod b;");
    press(&mut app, KeyCode::Char('c'));
    for character in "one ".chars() {
        press(&mut app, KeyCode::Char(character));
    }
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT));
    app.paste("two\r\nthree");
    terminal.draw(|frame| view::draw(frame, &mut app)).unwrap();
    let screen = terminal.backend().to_string();
    let lines: Vec<&str> = screen.lines().collect();
    let code = lines
        .iter()
        .position(|line| line.contains("+pub mod b;"))
        .unwrap();
    let divider = lines[code].rfind('│').unwrap();
    let right = |line: &str| line[divider..].to_owned();
    assert!(right(lines[code + 1]).contains("┃ Jong"), "{screen}");
    assert!(right(lines[code + 2]).contains("┃ one "), "{screen}");
    assert!(right(lines[code + 3]).contains("┃ two"), "{screen}");
    assert!(right(lines[code + 4]).contains("┃ three"), "{screen}");
    assert!(
        lines[39].contains("Comment on src/lib.rs:1 · enter · shift+enter new line"),
        "{screen}"
    );
    let cursor = terminal.get_cursor_position().unwrap();
    // Each line of the backend's text starts with a quote.
    let bar = lines[code + 4].chars().take_while(|c| *c != '┃').count() - 1;
    let column = bar + 2 + "three".len();
    assert_eq!((cursor.x as usize, cursor.y as usize), (column, code + 4));

    press(&mut app, KeyCode::Enter);
    assert_eq!(app.drafts.drafts[0].body, "one \ntwo\nthree");

    // e edits the draft in its place, and esc leaves it as it was.
    let card = app
        .rows
        .rows
        .iter()
        .position(|row| matches!(row, Row::Comment { .. }))
        .unwrap();
    move_to(&mut app, card);
    press(&mut app, KeyCode::Char('e'));
    let screen = render(&mut app, 110, 40);
    assert!(
        !screen.contains("· draft") && screen.contains("┃ Jong"),
        "{screen}"
    );
    assert_eq!(app.cursor, card);
    press(&mut app, KeyCode::Esc);
    let screen = render(&mut app, 110, 40);
    assert!(
        screen.contains("┃ Jong · draft") && screen.contains("┃ one "),
        "{screen}"
    );
    assert_eq!(app.cursor, card);
}

#[test]
fn text_longer_than_the_view_keeps_its_end_in_sight() {
    let mut app = app(DiffStyle::Unified);
    let mut terminal = Terminal::new(TestBackend::new(110, 12)).unwrap();
    terminal.draw(|frame| view::draw(frame, &mut app)).unwrap();
    move_on(&mut app, SectionKind::Staged, "pub mod b;");
    press(&mut app, KeyCode::Char('c'));
    for line in 1..=15 {
        app.paste(&format!("line {line}\n"));
    }
    app.paste("the end");
    terminal.draw(|frame| view::draw(frame, &mut app)).unwrap();
    let screen = terminal.backend().to_string();
    assert!(screen.contains("┃ the end"), "{screen}");
    let cursor = terminal.get_cursor_position().unwrap();
    let row = screen
        .lines()
        .position(|line| line.contains("┃ the end"))
        .unwrap();
    assert_eq!(usize::from(cursor.y), row, "{screen}");
}

#[test]
fn text_being_written_wraps_again_when_the_width_changes() {
    let mut app = app(DiffStyle::Unified);
    render(&mut app, 110, 30);
    move_on(&mut app, SectionKind::Staged, "pub mod b;");
    press(&mut app, KeyCode::Char('c'));
    app.paste(&"word ".repeat(14));
    let screen = render(&mut app, 60, 30);
    assert!(screen.contains("┃ ord word"), "{screen}");
}

#[test]
fn writing_a_comment_or_a_question_leaves_the_view_where_it_was() {
    let mut app = app(DiffStyle::Unified);
    app.agent = "claude".into();
    render(&mut app, 110, 14);
    let code = app
        .rows
        .rows
        .iter()
        .position(|row| matches!(row, Row::Line(code) if code.line.text == "fn main() {"))
        .unwrap();
    move_to(&mut app, code);
    let main_rs = app.rows.item_starts[2];
    app.scroll = main_rs - 3;
    let scroll = app.scroll;
    for key in ['a', 'c'] {
        press(&mut app, KeyCode::Char(key));
        press(&mut app, KeyCode::Char('x'));
        press(&mut app, KeyCode::Enter);
        assert_eq!((app.scroll, app.cursor), (scroll, code), "after {key}");
    }
}

#[test]
fn the_blank_half_beside_a_card_acts_on_nothing() {
    let mut app = app(DiffStyle::Split);
    render(&mut app, 110, 40);
    // Two drafts on the new side of a line, and one on the old side.
    for body in ["first", "second"] {
        move_on(&mut app, SectionKind::Staged, "pub mod b;");
        app.cursor_old = false;
        press(&mut app, KeyCode::Char('c'));
        press(&mut app, KeyCode::Char(body.chars().next().unwrap()));
        press(&mut app, KeyCode::Enter);
    }
    move_on(&mut app, SectionKind::Staged, "pub mod b;");
    app.cursor_old = true;
    press(&mut app, KeyCode::Char('c'));
    app.paste("one\ntwo\nthree");
    press(&mut app, KeyCode::Enter);
    // The space between the new side's drafts sits beside the old side's text.
    let gap = app
        .rows
        .rows
        .iter()
        .position(|row| matches!(row, Row::Beside(pair) if pair.1.is_gap()))
        .unwrap();
    move_to(&mut app, gap);
    app.cursor_old = false;
    press(&mut app, KeyCode::Char('d'));
    assert_eq!(app.drafts.drafts.len(), 3, "{}", render(&mut app, 110, 40));
}

#[test]
fn a_link_in_a_comment_is_found_where_its_text_shows() {
    let mut app = pull_request_app(vec![review_comment(
        1,
        None,
        "alice",
        "See [the repro](https://e.com/r) first.",
    )]);
    let screen = render(&mut app, 110, 40);
    let [link] = &app.links[..] else {
        panic!("{:?}", app.links);
    };
    assert_eq!(&*link.to, "https://e.com/r");
    // Each line of the backend's text starts with a quote.
    let line: Vec<char> = screen
        .lines()
        .nth(usize::from(link.y))
        .unwrap()
        .chars()
        .collect();
    let x = usize::from(link.x) + 1;
    let shown: String = line[x..x + usize::from(link.width)].iter().collect();
    assert_eq!(shown, "the repro", "{screen}");
}

#[test]
fn the_file_filter_keeps_the_files_whose_path_has_its_letters_in_order() {
    let mut app = app(DiffStyle::Unified);
    render(&mut app, 110, 30);
    press(&mut app, KeyCode::Char('f'));
    for character in "SRCRS".chars() {
        press(&mut app, KeyCode::Char(character));
    }
    let screen = render(&mut app, 110, 30);
    assert!(screen.contains("Filter files: SRCRS"), "{screen}");
    assert!(
        screen.contains("enter keeps it · esc clears it"),
        "{screen}"
    );
    assert!(
        screen.contains("lib.rs") && screen.contains("main.rs"),
        "{screen}"
    );
    assert!(
        !screen.contains("logo.png") && !screen.contains("README.md"),
        "{screen}"
    );

    press(&mut app, KeyCode::Enter);
    assert_eq!(app.rows.item_starts.len(), app.state.files.len());
    let screen = render(&mut app, 110, 30);
    assert!(screen.contains("Filter: SRCRS · 2 of 4"), "{screen}");
    assert_eq!(app.selected, 1);
    press(&mut app, KeyCode::Char('n'));
    assert_eq!(app.selected, 2);
    press(&mut app, KeyCode::Char('n'));
    assert_eq!(app.selected, 2, "README.md is left out");

    app.reload(review());
    assert!(!render(&mut app, 110, 30).contains("README.md"));
    press(&mut app, KeyCode::Char('f'));
    press(&mut app, KeyCode::Char('z'));
    assert!(render(&mut app, 110, 30).contains("No matching files"));

    press(&mut app, KeyCode::Esc);
    let screen = render(&mut app, 110, 30);
    assert!(
        screen.contains("README.md") && !screen.contains("Filter"),
        "{screen}"
    );
}

#[test]
fn filtering_from_the_walkthrough_filters_the_file_tree() {
    let mut app = walkthrough_app();
    render(&mut app, 110, 30);
    assert_eq!(app.view, super::app::View::Walkthrough);
    press(&mut app, KeyCode::Char('f'));
    assert!(app.view == super::app::View::Tree && app.filtering);
}

#[test]
fn a_filter_that_keeps_no_file_leaves_no_file_to_mark() {
    let mut app = app(DiffStyle::Unified);
    render(&mut app, 110, 30);
    for key in ['f', 'z'] {
        press(&mut app, KeyCode::Char(key));
    }
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Char('v'));
    assert!(app.marks.files.iter().all(|viewed| !viewed));
}

#[test]
fn a_walkthrough_that_opens_while_the_filter_is_typed_ends_the_typing() {
    let walkthrough = walkthrough_app().walkthrough.unwrap();
    let mut app = app(DiffStyle::Unified);
    render(&mut app, 110, 30);
    for key in ['f', 's'] {
        press(&mut app, KeyCode::Char(key));
    }
    app.open_walkthrough(walkthrough);
    press(&mut app, KeyCode::Char('q'));
    assert!(app.quit && app.filter == "s");
}

fn search(app: &mut App, query: &str) {
    press(app, KeyCode::Char('/'));
    for character in query.chars() {
        press(app, KeyCode::Char(character));
    }
}

#[test]
fn a_search_shows_the_files_it_finds_and_moves_between_its_matches() {
    let mut app = app(DiffStyle::Unified);
    let mut terminal = Terminal::new(TestBackend::new(110, 30)).unwrap();
    terminal.draw(|frame| view::draw(frame, &mut app)).unwrap();
    search(&mut app, "MOD");
    terminal.draw(|frame| view::draw(frame, &mut app)).unwrap();
    let screen = terminal.backend().to_string();
    assert!(screen.contains("Find in diffs: MOD  1/4"), "{screen}");
    assert!(
        !screen.contains("main.rs") && !screen.contains("README.md"),
        "{screen}"
    );
    let text = |app: &App| app.target_at(app.cursor, false).map(|target| target.text);
    assert_eq!(text(&app).as_deref(), Some("pub mod a;"));
    // The cell of a line's "mod", past the quote each line of the backend's text starts
    // with.
    let cell = |text: &str| {
        let y = screen.lines().position(|line| line.contains(text)).unwrap();
        let line = screen.lines().nth(y).unwrap().strip_prefix('"').unwrap();
        let x = line[..line.find(text).unwrap()].chars().count() + "-pub ".len();
        &terminal.backend().buffer()[(x as u16, y as u16)]
    };
    assert_eq!(cell("-pub mod a;").bg, ratatui::style::Color::Yellow);
    assert!(
        cell("+pub mod b;")
            .modifier
            .contains(ratatui::style::Modifier::REVERSED)
    );

    press(&mut app, KeyCode::Enter);
    assert_eq!(text(&app).as_deref(), Some("pub mod b;"));
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT));
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT));
    assert_eq!(text(&app).as_deref(), Some("pub mod c;"), "it comes round");

    press(&mut app, KeyCode::Esc);
    assert_eq!(text(&app).as_deref(), Some("pub mod c;"), "esc stays");
    let screen = render(&mut app, 110, 30);
    assert!(screen.contains("README.md") && !screen.contains("Find in"));
    // A line both sides of a split row show counts once.
    app.set_style(DiffStyle::Split);
    search(&mut app, "mod");
    assert!(render(&mut app, 110, 30).contains("/4 "));
}

#[test]
fn a_search_finds_paths_within_the_filter_and_opens_folded_files() {
    let mut app = app(DiffStyle::Unified);
    render(&mut app, 110, 30);
    search(&mut app, "readme");
    let screen = render(&mut app, 110, 30);
    assert!(screen.contains("1/1"), "{screen}");
    assert!(matches!(app.rows.rows[app.cursor], Row::File(3)));
    press(&mut app, KeyCode::Esc);

    let header = app.rows.item_starts[1];
    move_to(&mut app, header);
    press(&mut app, KeyCode::Char('z'));
    assert!(!render(&mut app, 110, 30).contains("pub mod a;"));
    search(&mut app, "mod a");
    assert!(render(&mut app, 110, 30).contains("pub mod a;"));
    press(&mut app, KeyCode::Esc);

    press(&mut app, KeyCode::Char('f'));
    for character in "main".chars() {
        press(&mut app, KeyCode::Char(character));
    }
    press(&mut app, KeyCode::Enter);
    search(&mut app, "mod");
    let screen = render(&mut app, 110, 30);
    assert!(
        screen.contains("No matches in diffs") && screen.contains("0/0"),
        "{screen}"
    );
}

#[test]
fn a_walkthrough_that_opens_during_a_search_closes_it() {
    let walkthrough = walkthrough_app().walkthrough.unwrap();
    let mut app = app(DiffStyle::Unified);
    render(&mut app, 110, 30);
    search(&mut app, "mod");
    app.open_walkthrough(walkthrough);
    press(&mut app, KeyCode::Char('w'));
    let screen = render(&mut app, 110, 30);
    assert!(
        app.search.is_none() && screen.contains("README.md"),
        "{screen}"
    );
    // Searching from the walkthrough searches the file tree.
    press(&mut app, KeyCode::Char('w'));
    press(&mut app, KeyCode::Char('/'));
    assert!(app.view == super::app::View::Tree && app.search.is_some());
}

#[test]
fn a_match_past_the_edge_of_a_long_line_comes_into_view() {
    let mut state = review();
    state.files[3].sections[0].patch = format!("@@ -0,0 +1 @@\n+{}needle\n", "x".repeat(300));
    let mut app = App::new(
        state,
        "Local changes".into(),
        DiffStyle::Unified,
        Keymap::default(),
        Mode::Dark,
        None,
        Viewed::in_memory(),
    );
    render(&mut app, 110, 30);
    search(&mut app, "needle");
    let screen = render(&mut app, 110, 30);
    let diff = screen
        .lines()
        .filter(|line| !line.contains("Find in diffs"));
    assert!(
        diff.into_iter().any(|line| line.contains("needle")),
        "{screen}"
    );
}

#[test]
fn closing_a_search_leaves_a_folded_file_open_on_the_last_match() {
    let mut app = app(DiffStyle::Unified);
    render(&mut app, 110, 30);
    let header = app.rows.item_starts[1];
    move_to(&mut app, header);
    press(&mut app, KeyCode::Char('z'));
    search(&mut app, "mod a");
    press(&mut app, KeyCode::Esc);
    let text = app.target_at(app.cursor, false).map(|target| target.text);
    assert_eq!(text.as_deref(), Some("pub mod a;"));
}

#[test]
fn a_match_in_a_path_is_set_apart_in_its_header() {
    let mut app = app(DiffStyle::Unified);
    let mut terminal = Terminal::new(TestBackend::new(110, 30)).unwrap();
    terminal.draw(|frame| view::draw(frame, &mut app)).unwrap();
    search(&mut app, "lib");
    terminal.draw(|frame| view::draw(frame, &mut app)).unwrap();
    let screen = terminal.backend().to_string();
    assert!(screen.contains("1/1"), "{screen}");
    let y = screen
        .lines()
        .position(|line| line.contains("▾ src/lib.rs"))
        .unwrap();
    let line = screen.lines().nth(y).unwrap().strip_prefix('"').unwrap();
    let x = line[..line.find("lib.rs").unwrap()].chars().count();
    let cell = &terminal.backend().buffer()[(x as u16, y as u16)];
    assert_eq!(cell.bg, ratatui::style::Color::Yellow, "{screen}");
}

#[test]
fn a_refresh_during_a_search_keeps_the_cursor_on_the_current_match() {
    let mut app = app(DiffStyle::Unified);
    render(&mut app, 110, 30);
    search(&mut app, "mod");
    press(&mut app, KeyCode::Enter);
    let text = |app: &App| app.target_at(app.cursor, false).map(|target| target.text);
    assert_eq!(text(&app).as_deref(), Some("pub mod b;"));
    app.reload(review());
    assert_eq!(text(&app).as_deref(), Some("pub mod b;"));
}

#[test]
fn a_search_counts_and_moves_by_line_as_codiff_does() {
    let mut state = review();
    state.files[3].sections[0].patch =
        "@@ -0,0 +1,2 @@\n+x.unwrap().unwrap()\n+y.unwrap()\n".into();
    let mut app = App::new(
        state,
        "Local changes".into(),
        DiffStyle::Unified,
        Keymap::default(),
        Mode::Dark,
        None,
        Viewed::in_memory(),
    );
    render(&mut app, 110, 30);
    search(&mut app, "unwrap");
    assert!(render(&mut app, 110, 30).contains("1/2"));
    press(&mut app, KeyCode::Enter);
    let text = app.target_at(app.cursor, false).map(|target| target.text);
    assert_eq!(text.as_deref(), Some("y.unwrap()"));
}

#[test]
fn a_box_over_the_diff_leaves_no_link_to_click_beneath_it() {
    let mut app = pull_request_app(vec![review_comment(
        1,
        None,
        "alice",
        "See [the repro](https://e.com/r) first.",
    )]);
    render(&mut app, 110, 40);
    assert!(!app.links.is_empty());
    press(&mut app, KeyCode::Char('?'));
    render(&mut app, 110, 40);
    assert!(app.links.is_empty(), "under the help");
    press(&mut app, KeyCode::Char('x'));
    press(&mut app, KeyCode::Char('S'));
    render(&mut app, 110, 40);
    assert!(
        app.chooser.is_some() && app.links.is_empty(),
        "under the review's choices"
    );
}
