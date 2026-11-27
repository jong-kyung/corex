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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fits_and_measures_by_cells() {
        assert_eq!(fit("가나다", 5), "가나 ");
        assert_eq!(width(&sanitize("\tx\u{1b}")), 6);
    }
}
