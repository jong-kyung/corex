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

/// Breaks text being typed into lines of at most `cells` cells at any character, so its
/// spaces stay as typed and the cursor goes where the next character will. Each line
/// break starts a line, and a full last line has an empty one after it for the cursor.
pub fn break_lines(text: &str, cells: usize) -> Vec<String> {
    let cells = cells.max(1);
    let mut lines = Vec::new();
    let mut used = 0;
    for paragraph in text.split('\n') {
        let mut line = String::new();
        used = 0;
        for character in sanitize(paragraph).chars() {
            let cells_of = character.width().unwrap_or(0);
            if used + cells_of > cells && !line.is_empty() {
                lines.push(std::mem::take(&mut line));
                used = 0;
            }
            line.push(character);
            used += cells_of;
        }
        lines.push(line);
    }
    if used >= cells {
        lines.push(String::new());
    }
    lines
}

/// Like [`wrap`], but each line keeps its indentation.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_text_breaks_at_any_character_and_keeps_its_spaces() {
        assert_eq!(break_lines("ab cd", 3), ["ab ", "cd"]);
        assert_eq!(break_lines("한글자", 4), ["한글", "자"]);
        assert_eq!(break_lines("a\n", 3), ["a", ""]);
        // A full last line leaves room for the cursor below it.
        assert_eq!(break_lines("abc", 3), ["abc", ""]);
    }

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
