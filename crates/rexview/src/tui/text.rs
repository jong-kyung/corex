//! Terminal-safe text: file content with control characters replaced, measured and cut
//! in terminal cells.

use unicode_width::UnicodeWidthChar;

/// Replaces tabs and control characters so file content can't move the cursor or
/// send escape sequences to the terminal.
pub fn sanitize(text: &str) -> String {
    let text = text.strip_suffix('\r').unwrap_or(text);
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        let (shown, count) = shown(character);
        out.extend(&shown[..count]);
    }
    out
}

/// What one character of file content looks like on screen: a tab becomes four
/// spaces and any other control character, including a carriage return inside a
/// line, becomes `·`.
pub fn shown(character: char) -> ([char; 4], usize) {
    match character {
        '\t' => ([' '; 4], 4),
        character if character.is_control() => (['·'; 4], 1),
        character => ([character; 4], 1),
    }
}

/// `text` for a message printed to the terminal, with control characters other than
/// line breaks and tabs written out, such as `\u{1b}`, so text from a file or another
/// program can't send escape sequences.
pub fn printable(text: &str) -> String {
    text.chars()
        .map(|character| match character {
            '\n' | '\t' => character.to_string(),
            character if character.is_control() => character.escape_default().to_string(),
            character => character.to_string(),
        })
        .collect()
}

/// The number of terminal cells `text` takes.
pub fn width(text: &str) -> usize {
    text.chars()
        .map(|character| character.width().unwrap_or(0))
        .sum()
}

/// Cuts `text` to `width` terminal cells and pads it with spaces to exactly that width.
pub fn fit(text: &str, width: usize) -> String {
    let mut out = String::new();
    let mut used = 0;
    for character in text.chars() {
        let cells = character.width().unwrap_or(0);
        if used + cells > width {
            break;
        }
        out.push(character);
        used += cells;
    }
    out.extend(std::iter::repeat_n(' ', width - used));
    out
}

/// Breaks `text` into lines of at most `cells` cells at spaces. Each line of `text`
/// starts a new paragraph, and a word longer than a line is cut.
pub fn wrap(text: &str, cells: usize) -> Vec<String> {
    let cells = cells.max(1);
    let mut lines = Vec::new();
    for paragraph in text.lines() {
        let first = lines.len();
        let mut line = String::new();
        for word in paragraph.split_whitespace() {
            let word = sanitize(word);
            let needed = if line.is_empty() {
                width(&word)
            } else {
                width(&line) + 1 + width(&word)
            };
            if needed > cells && !line.is_empty() {
                lines.push(std::mem::take(&mut line));
            }
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(&word);
            while width(&line) > cells {
                let mut cut = fit(&line, cells).trim_end().len();
                // A character wider than the whole line still takes a line of its own.
                if cut == 0 {
                    cut = line.chars().next().map_or(line.len(), char::len_utf8);
                }
                lines.push(line[..cut].to_owned());
                line = line[cut..].to_owned();
            }
        }
        // An empty paragraph keeps its blank line, but a cut that ended a line adds none.
        if !line.is_empty() || lines.len() == first {
            lines.push(line);
        }
    }
    lines
}

/// Like [`wrap`], but each line keeps its indentation, as code in an agent's answer needs.
pub fn wrap_indented(text: &str, cells: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for line in text.lines() {
        let body = line.trim_start();
        if body.is_empty() {
            lines.push(String::new());
            continue;
        }
        let indent = line[..line.len() - body.len()].replace('\t', "    ");
        let room = cells.saturating_sub(width(&indent)).max(1);
        lines.extend(
            wrap(body, room)
                .into_iter()
                .map(|part| format!("{indent}{part}")),
        );
    }
    lines
}

/// A piece of a line of markdown, and whether it is code or bold.
#[derive(Debug, PartialEq, Eq)]
pub struct Part {
    pub text: String,
    pub code: bool,
    pub bold: bool,
}

/// The pieces of a line of markdown, without their marks: a backtick starts or ends code,
/// two asterisks outside code start or end bold, and a backslash takes either as it is.
pub fn parts(line: &str) -> Vec<Part> {
    scan(line).0
}

/// The pieces of a line of markdown, and where the code and the bold that nothing closes
/// open.
fn scan(line: &str) -> (Vec<Part>, Option<usize>, Option<usize>) {
    let (mut parts, mut text) = (Vec::new(), String::new());
    let (mut code, mut bold): (Option<usize>, Option<usize>) = (None, None);
    let mut at = 0;
    while let Some(character) = line[at..].chars().next() {
        let rest = &line[at..];
        if let Some(escaped @ ('`' | '*' | '\\')) =
            rest.strip_prefix('\\').and_then(|rest| rest.chars().next())
        {
            text.push(escaped);
            at += 2;
            continue;
        }
        let mark = match character {
            '`' => 1,
            '*' if code.is_none() && rest.starts_with("**") => 2,
            _ => 0,
        };
        if mark == 0 {
            text.push(character);
            at += character.len_utf8();
            continue;
        }
        if !text.is_empty() {
            let text = std::mem::take(&mut text);
            parts.push(Part {
                text,
                code: code.is_some(),
                bold: bold.is_some(),
            });
        }
        let open = if mark == 1 { &mut code } else { &mut bold };
        *open = match open {
            Some(_) => None,
            None => Some(at),
        };
        at += mark;
    }
    if !text.is_empty() {
        parts.push(Part {
            text,
            code: code.is_some(),
            bold: bold.is_some(),
        });
    }
    (parts, code, bold)
}

/// `line` with each mark that nothing closes taken as it is, as markdown does.
fn matched(line: &str) -> String {
    let mut line = line.to_owned();
    loop {
        match scan(&line) {
            (_, Some(at), _) => line.insert(at, '\\'),
            (_, None, Some(at)) => line.replace_range(at..at + 2, "\\*\\*"),
            (_, None, None) => return line,
        }
    }
}

/// A line that opens or closes a code block: its mark, how many, and what follows them.
fn fence(line: &str) -> Option<(char, usize, &str)> {
    let line = line.trim_start();
    let mark = line
        .chars()
        .next()
        .filter(|mark| matches!(mark, '`' | '~'))?;
    let length = line
        .chars()
        .take_while(|character| *character == mark)
        .count();
    let rest = line[length..].trim();
    (length >= 3 && !(mark == '`' && rest.contains('`'))).then_some((mark, length, rest))
}

/// `line` in pieces of at most `cells` cells, keeping its spaces.
fn cut(line: &str, cells: usize) -> Vec<String> {
    let mut pieces = vec![String::new()];
    for character in line.chars() {
        let cells_of = |text: &str| width(text) + width(character.encode_utf8(&mut [0; 4]));
        if pieces
            .last()
            .is_some_and(|last| !last.is_empty() && cells_of(last) > cells)
        {
            pieces.push(String::new());
        }
        if let Some(last) = pieces.last_mut() {
            last.push(character);
        }
    }
    pieces
}

/// An agent's answer in markdown, as lines of at most `cells` cells, with whether each is
/// code. A code block's lines leave two cells for the indent code takes. A heading turns
/// bold, and each line closes the code and bold it leaves open and the next opens them
/// again, so every line can be drawn alone.
pub fn markdown(text: &str, cells: usize) -> Vec<(String, bool)> {
    let mut lines = Vec::new();
    let mut fenced: Option<(char, usize)> = None;
    for line in text.lines() {
        match (fenced, fence(line)) {
            (None, Some((mark, length, _))) => fenced = Some((mark, length)),
            (Some((open, least)), Some((mark, length, ""))) if mark == open && length >= least => {
                fenced = None
            }
            (Some(_), _) => lines.extend(
                cut(&sanitize(line), cells.saturating_sub(2).max(1))
                    .into_iter()
                    .map(|piece| (piece, true)),
            ),
            (None, None) if line.trim().is_empty() => lines.push((String::new(), false)),
            (None, None) => {
                let body = line.trim_start();
                let line = match body.trim_start_matches('#').strip_prefix(' ') {
                    Some(heading) if body.starts_with('#') => {
                        format!("**{}**", heading.trim().replace("**", ""))
                    }
                    _ => line.to_owned(),
                };
                let (mut code, mut bold) = (false, false);
                for mut part in wrap_indented(&matched(&line), cells) {
                    let indent = part.len() - part.trim_start().len();
                    let reopen = match (bold, code) {
                        (true, true) => "**`",
                        (true, false) => "**",
                        (false, true) => "`",
                        (false, false) => "",
                    };
                    part.insert_str(indent, reopen);
                    let (_, open_code, open_bold) = scan(&part);
                    (code, bold) = (open_code.is_some(), open_bold.is_some());
                    if code {
                        part.push('`');
                    }
                    if bold {
                        part.push_str("**");
                    }
                    lines.push((part, false));
                }
            }
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrapping_keeps_indentation() {
        assert_eq!(
            wrap_indented("if x:\n    raise ValueError(\"too big\")\n\n\tdone", 16),
            [
                "if x:",
                "    raise",
                "    ValueError(\"",
                "    too big\")",
                "",
                "    done"
            ]
        );
    }

    #[test]
    fn reads_an_answers_markdown() {
        let lines = markdown(
            "## Why\n\nRun `cargo test -q` first.\n**very long bold text**\n```rust\nfn x() {\n\trun();\n}\n```\n- one\n  - two",
            12,
        );
        let text = |code: bool, line: &str| (line.to_owned(), code);
        assert_eq!(
            lines,
            [
                text(false, "**Why**"),
                text(false, ""),
                text(false, "Run `cargo`"),
                text(false, "`test -q`"),
                text(false, "first."),
                text(false, "**very long**"),
                text(false, "**bold text**"),
                text(true, "fn x() {"),
                text(true, "    run();"),
                text(true, "}"),
                text(false, "- one"),
                text(false, "  - two"),
            ]
        );
    }

    #[test]
    fn code_and_bold_read_together() {
        let part = |text: &str, code: bool, bold: bool| Part {
            text: text.to_owned(),
            code,
            bold,
        };
        assert_eq!(
            parts("**Use `run()` here**"),
            [
                part("Use ", false, true),
                part("run()", true, true),
                part(" here", false, true)
            ]
        );
        assert_eq!(
            parts("Pass `**kwargs` on"),
            [
                part("Pass ", false, false),
                part("**kwargs", true, false),
                part(" on", false, false)
            ]
        );
        let lines = |text: &str, cells: usize| -> Vec<String> {
            markdown(text, cells)
                .into_iter()
                .map(|(line, _)| line)
                .collect()
        };
        assert_eq!(
            lines("Pass `**kwargs` to the call, 2**10.", 12),
            ["Pass", "`**kwargs`", "to the call,", "2\\*\\*10."]
        );
        assert_eq!(parts("2\\*\\*10."), [part("2**10.", false, false)]);
        assert_eq!(lines("# Use **this**", 20), ["**Use this**"]);
    }

    #[test]
    fn code_blocks_keep_their_text_and_fences() {
        let code = |text: &str, cells: usize| -> Vec<(String, bool)> { markdown(text, cells) };
        let line = |text: &str| (text.to_owned(), true);
        // Each line breaks to leave room for the indent the card gives code.
        assert_eq!(
            code("```\n0123456789abcdef\n```", 12),
            [line("0123456789"), line("abcdef")]
        );
        assert_eq!(code("~~~\n`x` and **y**\n~~~", 20), [line("`x` and **y**")]);
        assert_eq!(
            code("````\n```\nin\n````\nout", 20),
            [line("```"), line("in"), ("out".to_owned(), false)]
        );
        assert_eq!(
            code("```rust\na\n```rust\nb\n```", 20),
            [line("a"), line("```rust"), line("b")]
        );
    }

    #[test]
    fn fits_and_measures_by_cells() {
        assert_eq!(fit("가나다", 5), "가나 ");
        assert_eq!(wrap("one two three four", 9), ["one two", "three", "four"]);
        assert_eq!(wrap("first\n\nsecond", 20), ["first", "", "second"]);
        assert_eq!(wrap("abcdefghij", 4), ["abcd", "efgh", "ij"]);
        assert_eq!(
            wrap("가나", 1),
            ["가", "나"],
            "a character wider than the line still moves on"
        );
        assert_eq!(width(&sanitize("\tx\u{1b}")), 6);
    }
}
