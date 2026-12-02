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

/// The pieces of a line of markdown, without their marks, as CommonMark reads code and
/// bold: a run of backticks starts code that a run as long ends, taking what is between
/// as it is, two asterisks outside code start or end bold, a backslash outside code takes
/// a mark as it is, and a mark nothing closes shows as it is.
pub fn parts(line: &str) -> Vec<Part> {
    // Code first, then the text between it, each character with whether it is taken as
    // it is.
    enum Piece {
        Code(String),
        Text(Vec<(char, bool)>),
    }
    let chars: Vec<char> = line.chars().collect();
    let run = |at: usize| chars[at..].iter().take_while(|c| **c == '`').count();
    let mut pieces = Vec::new();
    let mut text = Vec::new();
    let mut at = 0;
    while let Some(&character) = chars.get(at) {
        match (character, chars.get(at + 1)) {
            ('\\', Some(&escaped @ ('`' | '*' | '\\'))) => {
                text.push((escaped, true));
                at += 2;
            }
            ('`', _) => {
                let length = run(at);
                let end = (at + length..chars.len())
                    .find(|&end| chars[end - 1] != '`' && run(end) == length);
                match end {
                    Some(end) => {
                        if !text.is_empty() {
                            pieces.push(Piece::Text(std::mem::take(&mut text)));
                        }
                        let code: String = chars[at + length..end].iter().collect();
                        // One space on each side sets apart code that starts or ends with
                        // a backtick.
                        let padded = code.len() > 2
                            && code.starts_with(' ')
                            && code.ends_with(' ')
                            && code.chars().any(|character| character != ' ');
                        let code = match padded {
                            true => code[1..code.len() - 1].to_owned(),
                            false => code,
                        };
                        pieces.push(Piece::Code(code));
                        at = end + length;
                    }
                    None => {
                        text.extend(std::iter::repeat_n(('`', true), length));
                        at += length;
                    }
                }
            }
            _ => {
                text.push((character, false));
                at += 1;
            }
        }
    }
    if !text.is_empty() {
        pieces.push(Piece::Text(text));
    }
    // Then bold, from marks that pair up in order, the last one alone taken as it is.
    let mut marks = Vec::new();
    for (index, piece) in pieces.iter().enumerate() {
        if let Piece::Text(text) = piece {
            let mut at = 0;
            while at + 1 < text.len() {
                if text[at] == ('*', false) && text[at + 1] == ('*', false) {
                    marks.push((index, at));
                    at += 2;
                } else {
                    at += 1;
                }
            }
        }
    }
    if marks.len() % 2 == 1 {
        marks.pop();
    }
    let mut parts: Vec<Part> = Vec::new();
    let mut push = |text: String, code: bool, bold: bool| match parts.last_mut() {
        _ if text.is_empty() => {}
        Some(last) if (last.code, last.bold) == (code, bold) => last.text.push_str(&text),
        _ => parts.push(Part { text, code, bold }),
    };
    let mut bold = false;
    for (index, piece) in pieces.into_iter().enumerate() {
        match piece {
            Piece::Code(code) => push(code, true, bold),
            Piece::Text(text) => {
                let mut run = String::new();
                let mut at = 0;
                while let Some(&(character, _)) = text.get(at) {
                    if marks.contains(&(index, at)) {
                        push(std::mem::take(&mut run), false, bold);
                        bold = !bold;
                        at += 2;
                    } else {
                        run.push(character);
                        at += 1;
                    }
                }
                push(run, false, bold);
            }
        }
    }
    parts
}

/// `parts` written as markdown that [`parts`] reads back as they are.
fn write(parts: &[Part]) -> String {
    let mut out = String::new();
    let mut bold = false;
    for part in parts {
        if part.bold != bold {
            out.push_str("**");
            bold = part.bold;
        }
        if part.code {
            let longest = part
                .text
                .split(|character| character != '`')
                .map(str::len)
                .max()
                .unwrap_or(0);
            let marks = "`".repeat(longest + 1);
            let text = &part.text;
            let pad = text.starts_with('`')
                || text.ends_with('`')
                || (text.starts_with(' ') && text.ends_with(' '));
            let pad = if pad { " " } else { "" };
            out.push_str(&format!("{marks}{pad}{text}{pad}{marks}"));
        } else {
            for character in part.text.chars() {
                if matches!(character, '`' | '*' | '\\') {
                    out.push('\\');
                }
                out.push(character);
            }
        }
    }
    if bold {
        out.push_str("**");
    }
    out
}

/// The text of `parts` wrapped to `cells` cells as [`wrap_indented`] wraps it, each line
/// in its pieces.
fn wrap_parts(parts: &[Part], cells: usize) -> Vec<Vec<Part>> {
    let styled: Vec<(char, bool, bool)> = parts
        .iter()
        .flat_map(|part| {
            let text = sanitize(&part.text);
            text.chars()
                .map(|character| (character, part.code, part.bold))
                .collect::<Vec<_>>()
        })
        .collect();
    let indent = styled
        .iter()
        .take_while(|(character, ..)| *character == ' ')
        .count();
    let body = &styled[indent..];
    let text: String = body.iter().map(|(character, ..)| character).collect();
    let mut at = 0;
    let mut lines = Vec::new();
    for piece in wrap(&text, cells.saturating_sub(indent).max(1)) {
        let mut line: Vec<Part> = Vec::new();
        if indent > 0 {
            line.push(Part {
                text: " ".repeat(indent),
                code: false,
                bold: false,
            });
        }
        let mut push = |character: char, code: bool, bold: bool| match line.last_mut() {
            Some(last) if (last.code, last.bold) == (code, bold) => last.text.push(character),
            _ => line.push(Part {
                text: character.to_string(),
                code,
                bold,
            }),
        };
        for character in piece.chars() {
            // Wrapping joins words with one space and drops the rest between them.
            if character == ' '
                && let Some(&(_, code, bold)) = body.get(at)
            {
                while body
                    .get(at)
                    .is_some_and(|(character, ..)| character.is_whitespace())
                {
                    at += 1;
                }
                push(' ', code, bold);
                continue;
            }
            while body.get(at).is_some_and(|(other, ..)| *other != character) {
                at += 1;
            }
            if let Some(&(character, code, bold)) = body.get(at) {
                push(character, code, bold);
                at += 1;
            }
        }
        lines.push(line);
    }
    lines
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
/// code. A code block's lines leave two cells for the indent code takes. Other lines wrap
/// by the text they show, each written with its own marks so it can be drawn alone, and a
/// heading turns bold.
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
                let heading = body
                    .trim_start_matches('#')
                    .strip_prefix(' ')
                    .filter(|_| body.starts_with('#'));
                let mut parts = parts(heading.map_or(line, str::trim));
                if heading.is_some() {
                    for part in &mut parts {
                        part.bold = true;
                    }
                }
                lines.extend(
                    wrap_parts(&parts, cells)
                        .iter()
                        .map(|line| (write(line), false)),
                );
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
            ["Pass", "`**kwargs` to", "the call,", "2\\*\\*10."]
        );
        assert_eq!(parts("2\\*\\*10."), [part("2**10.", false, false)]);
        assert_eq!(lines("# Use **this**", 20), ["**Use this**"]);
    }

    #[test]
    fn marks_follow_markdown_through_wrapping() {
        let shown = |text: &str, cells: usize| -> Vec<Vec<(String, bool, bool)>> {
            markdown(text, cells)
                .into_iter()
                .map(|(line, _)| {
                    parts(&line)
                        .into_iter()
                        .map(|part| (part.text, part.code, part.bold))
                        .collect()
                })
                .collect()
        };
        let piece = |text: &str, code: bool, bold: bool| (text.to_owned(), code, bold);
        // A mark where a long word breaks stays whole.
        assert_eq!(
            shown("abcd**efgh**", 5),
            [
                vec![piece("abcd", false, false), piece("e", false, true)],
                vec![piece("fgh", false, true)]
            ]
        );
        // A backslash in code is code.
        assert_eq!(
            shown(r"`\*` and `\\srv`", 30),
            [vec![
                piece(r"\*", true, false),
                piece(" and ", false, false),
                piece(r"\\srv", true, false)
            ]]
        );
        // A heading turns bold and keeps its code as it is.
        assert_eq!(
            shown("# Pass `**kwargs`", 30),
            [vec![
                piece("Pass ", false, true),
                piece("**kwargs", true, true)
            ]]
        );
        // Code holds backticks shorter than the run it starts with.
        assert_eq!(
            shown("Use `` `name` `` here", 30),
            [vec![
                piece("Use ", false, false),
                piece("`name`", true, false),
                piece(" here", false, false)
            ]]
        );
        // The marks take no room, so a line holds as much text as it can show.
        assert_eq!(shown("ab `cd` ef", 8).len(), 1);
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
