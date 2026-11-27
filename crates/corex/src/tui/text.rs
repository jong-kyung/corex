//! Terminal-safe text: file content with control characters replaced, measured and cut
//! in terminal cells.

use unicode_width::UnicodeWidthChar;

/// Replaces tabs and control characters so file content can't move the cursor or
/// send escape sequences to the terminal.
pub fn sanitize(text: &str) -> String {
    let text = text.strip_suffix('\r').unwrap_or(text);
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '\t' => out.push_str("    "),
            character if character.is_control() => out.push('·'),
            character => out.push(character),
        }
    }
    out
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

/// Drops the first `cells` terminal cells of `text`. A wide character cut in half
/// leaves a space for its visible half.
pub fn skip_cells(text: &str, cells: usize) -> String {
    let mut skipped = 0;
    let mut out = String::new();
    for character in text.chars() {
        if skipped >= cells {
            out.push(character);
            continue;
        }
        skipped += character.width().unwrap_or(0);
        if skipped > cells {
            out.push(' ');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_and_fits_by_cells() {
        assert_eq!(skip_cells("abcdef", 2), "cdef");
        assert_eq!(skip_cells("가나다", 1), " 나다");
        assert_eq!(skip_cells("ab", 5), "");
        assert_eq!(fit("가나다", 5), "가나 ");
        assert_eq!(width(&sanitize("\tx\u{1b}")), 6);
    }
}
