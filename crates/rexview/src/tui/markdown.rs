//! An agent's answer in markdown, as the lines a card shows: CommonMark read by
//! pulldown-cmark, with its text wrapped to the card and set apart by how it looks.

use pulldown_cmark::{Event, Parser, Tag, TagEnd};

use super::text::{sanitize, width, wrap};

/// How a piece of text looks.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Look {
    pub code: bool,
    pub bold: bool,
    pub italic: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub text: String,
    pub look: Look,
}

/// A line of an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shown {
    Text(Vec<Part>),
    /// A line of a code block, as it is.
    Code(String),
}

/// The lines of `text`, at most `cells` cells wide. A code block's lines leave two cells
/// for the indent a card gives code.
pub fn markdown(text: &str, cells: usize) -> Vec<Shown> {
    let mut writer = Writer {
        cells,
        lines: Vec::new(),
        line: Vec::new(),
        first: None,
        indents: Vec::new(),
        lists: Vec::new(),
        bold: 0,
        italic: 0,
        heading: false,
        code_block: false,
    };
    for event in Parser::new(text) {
        writer.take(event);
    }
    writer.flush();
    writer.lines
}

struct Writer {
    cells: usize,
    lines: Vec<Shown>,
    /// The text of the line being read, wrapped once it ends.
    line: Vec<Part>,
    /// What starts the line being read, such as a list item's marker, when it isn't the
    /// indent the lines after it take.
    first: Option<String>,
    /// What each list item and quote around the line puts before it.
    indents: Vec<String>,
    /// Each list around the line, by the number of its next item if it counts them.
    lists: Vec<Option<u64>>,
    bold: usize,
    italic: usize,
    heading: bool,
    code_block: bool,
}

impl Writer {
    fn look(&self) -> Look {
        Look {
            code: false,
            bold: self.bold > 0 || self.heading,
            italic: self.italic > 0,
        }
    }

    fn indent(&self) -> String {
        self.indents.concat()
    }

    fn push(&mut self, text: &str, look: Look) {
        match self.line.last_mut() {
            Some(last) if last.look == look => last.text.push_str(text),
            _ if text.is_empty() => {}
            _ => self.line.push(Part {
                text: text.to_owned(),
                look,
            }),
        }
    }

    /// Ends the line being read, wrapped to the card after what starts it. A list item's
    /// marker waits for the item's text, which a paragraph's start comes before.
    fn flush(&mut self) {
        if self.line.is_empty() {
            return;
        }
        let rest = self.indent();
        let first = self.first.take().unwrap_or_else(|| rest.clone());
        let parts = std::mem::take(&mut self.line);
        let room = self.cells.saturating_sub(width(&rest)).max(1);
        for (index, mut line) in wrap_parts(&parts, room).into_iter().enumerate() {
            let prefix = if index == 0 { &first } else { &rest };
            if !prefix.is_empty() {
                line.insert(
                    0,
                    Part {
                        text: prefix.clone(),
                        look: Look::default(),
                    },
                );
            }
            self.lines.push(Shown::Text(line));
        }
    }

    /// Shows a list item's marker that no text took, on a line of its own.
    fn marker(&mut self) {
        if let Some(first) = self.first.take() {
            self.lines.push(Shown::Text(vec![Part {
                text: first,
                look: Look::default(),
            }]));
        }
    }

    /// Leaves a blank line before a block, as markdown does between paragraphs, except
    /// within a list, whose items follow each other.
    fn gap(&mut self) {
        self.flush();
        let blank = matches!(self.lines.last(), Some(Shown::Text(line)) if line.is_empty());
        if self.lists.is_empty() && !self.lines.is_empty() && !blank {
            self.lines.push(Shown::Text(Vec::new()));
        }
    }

    fn take(&mut self, event: Event) {
        match event {
            Event::Start(Tag::Paragraph | Tag::HtmlBlock) => self.gap(),
            Event::End(TagEnd::Paragraph | TagEnd::HtmlBlock) => self.flush(),
            Event::Start(Tag::Heading { .. }) => {
                self.gap();
                self.heading = true;
            }
            Event::End(TagEnd::Heading(_)) => {
                self.flush();
                self.heading = false;
            }
            Event::Start(Tag::BlockQuote(_)) => {
                self.gap();
                self.indents.push("> ".to_owned());
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                self.flush();
                self.indents.pop();
            }
            Event::Start(Tag::CodeBlock(_)) => {
                self.gap();
                self.marker();
                self.code_block = true;
            }
            Event::End(TagEnd::CodeBlock) => self.code_block = false,
            Event::Start(Tag::List(start)) => {
                self.gap();
                self.lists.push(start);
            }
            Event::End(TagEnd::List(_)) => {
                self.flush();
                self.lists.pop();
            }
            Event::Start(Tag::Item) => {
                self.flush();
                self.marker();
                let marker = match self.lists.last_mut() {
                    Some(Some(number)) => {
                        *number += 1;
                        format!("{}. ", *number - 1)
                    }
                    _ => "- ".to_owned(),
                };
                self.first = Some(format!("{}{marker}", self.indent()));
                self.indents.push(" ".repeat(width(&marker)));
            }
            Event::End(TagEnd::Item) => {
                self.flush();
                self.marker();
                self.indents.pop();
            }
            Event::Start(Tag::Strong) => self.bold += 1,
            Event::End(TagEnd::Strong) => self.bold -= 1,
            Event::Start(Tag::Emphasis) => self.italic += 1,
            Event::End(TagEnd::Emphasis) => self.italic -= 1,
            Event::Text(text) if self.code_block => {
                let indent = self.indent();
                let room = self.cells.saturating_sub(2).max(1);
                for line in text.lines() {
                    for piece in cut(&sanitize(&format!("{indent}{line}")), room) {
                        self.lines.push(Shown::Code(piece));
                    }
                }
            }
            Event::Text(text) | Event::Html(text) | Event::InlineHtml(text) => {
                // Raw HTML shows as its text, one line at a time.
                let mut lines = text.split('\n').peekable();
                while let Some(line) = lines.next() {
                    self.push(line, self.look());
                    if lines.peek().is_some() {
                        self.flush();
                    }
                }
            }
            Event::Code(code) => {
                let look = Look {
                    code: true,
                    ..self.look()
                };
                self.push(&code, look);
            }
            Event::SoftBreak => self.push(" ", self.look()),
            Event::HardBreak => self.flush(),
            Event::Rule => {
                self.gap();
                self.lines.push(Shown::Text(vec![Part {
                    text: "───".to_owned(),
                    look: Look::default(),
                }]));
            }
            _ => {}
        }
    }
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

/// The text of `parts` wrapped to `cells` cells as [`wrap`] wraps it, each line in its
/// pieces.
fn wrap_parts(parts: &[Part], cells: usize) -> Vec<Vec<Part>> {
    // Code's spaces at its ends and in runs are its own, which wrapping must neither
    // break at nor fold, so they stand in as a character it takes for a letter.
    const KEPT_SPACE: char = '\u{E000}';
    let styled: Vec<(char, Look)> = parts
        .iter()
        .flat_map(|part| {
            let text: Vec<char> = sanitize(&part.text).chars().collect();
            let kept = |at: usize| {
                part.look.code
                    && text[at] == ' '
                    && (at == 0
                        || at + 1 == text.len()
                        || text[at - 1] == ' '
                        || text[at + 1] == ' ')
            };
            (0..text.len())
                .map(|at| {
                    let character = if kept(at) { KEPT_SPACE } else { text[at] };
                    (character, part.look)
                })
                .collect::<Vec<_>>()
        })
        .collect();
    let text: String = styled.iter().map(|(character, _)| character).collect();
    let mut at = 0;
    let mut lines = Vec::new();
    for piece in wrap(&text, cells) {
        let mut line: Vec<Part> = Vec::new();
        let mut push = |character: char, look: Look| match line.last_mut() {
            Some(last) if last.look == look => last.text.push(character),
            _ => line.push(Part {
                text: character.to_string(),
                look,
            }),
        };
        for character in piece.chars() {
            // Wrapping joins words with one space and drops the rest between them.
            if character == ' '
                && let Some(&(_, look)) = styled.get(at)
            {
                while styled
                    .get(at)
                    .is_some_and(|(character, _)| character.is_whitespace())
                {
                    at += 1;
                }
                push(' ', look);
                continue;
            }
            while styled.get(at).is_some_and(|(other, _)| *other != character) {
                at += 1;
            }
            if let Some(&(character, look)) = styled.get(at) {
                push(
                    if character == KEPT_SPACE {
                        ' '
                    } else {
                        character
                    },
                    look,
                );
                at += 1;
            }
        }
        lines.push(line);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The lines as text, with code in backticks, bold in asterisks, italic in
    /// underscores, and a code block's lines after a bar.
    fn shown(text: &str, cells: usize) -> Vec<String> {
        markdown(text, cells)
            .into_iter()
            .map(|line| match line {
                Shown::Code(code) => format!("|{code}"),
                Shown::Text(parts) => parts
                    .iter()
                    .map(|part| {
                        let mut text = part.text.clone();
                        if part.look.code {
                            text = format!("`{text}`");
                        }
                        if part.look.italic {
                            text = format!("_{text}_");
                        }
                        if part.look.bold {
                            text = format!("*{text}*");
                        }
                        text
                    })
                    .collect(),
            })
            .collect()
    }

    #[test]
    fn reads_headings_paragraphs_lists_and_code_blocks() {
        assert_eq!(
            shown(
                "## Why\nRun `cargo test -q` first.\n**very long bold text**\n\n```rust\nfn x() {\n\trun();\n}\n```\n- one\n  - two\n3. three\n\n> quoted *here*",
                12
            ),
            [
                "*Why*",
                "",
                "Run `cargo`",
                "`test -q`",
                "first. *very*",
                "*long bold*",
                "*text*",
                "",
                "|fn x() {",
                "|    run();",
                "|}",
                "",
                "- one",
                "  - two",
                "",
                "3. three",
                "",
                "> quoted",
                "> _here_",
            ]
        );
    }

    #[test]
    fn items_keep_their_markers_with_blank_lines_between_them() {
        assert_eq!(
            shown(
                "1. First\n\n2. Second\n   more\n\n- \n- ```\n  code\n  ```\n- - nested",
                20
            ),
            [
                "1. First",
                "2. Second more",
                "",
                "- ",
                "- ",
                "|  code",
                "- ",
                "  - nested"
            ]
        );
    }

    #[test]
    fn keeps_what_commonmark_takes_as_it_is() {
        // Asterisks set apart by spaces, or with nothing to pair with, are text.
        assert_eq!(
            shown("2 ** 10 + 3 ** 2, 2**10, and a **b** c", 60),
            ["2 ** 10 + 3 ** 2, 2**10, and a *b* c"]
        );
        // Code takes backslashes and asterisks as they are, and backticks shorter than
        // the run it starts with.
        assert_eq!(
            shown(r"`\*` and `\\srv`, `**kwargs`, `` `name` ``", 60),
            [r"`\*` and `\\srv`, `**kwargs`, ``name``"]
        );
        // A heading turns bold and keeps its code as it is.
        assert_eq!(shown("# Pass `**kwargs`", 30), ["*Pass **`**kwargs`*"]);
        // Code keeps its spaces, even when they are all it holds.
        assert_eq!(
            shown("Set it to ` `, or `a  b`.", 40),
            ["Set it to ` `, or `a  b`."]
        );
    }

    #[test]
    fn wraps_by_what_shows() {
        // A mark where a long word breaks takes no room and stays whole.
        assert_eq!(shown("abcd**efgh**", 5), ["abcd*e*", "*fgh*"]);
        assert_eq!(shown("ab `cd` ef", 8), ["ab `cd` ef"]);
        // Raw HTML keeps its lines.
        assert_eq!(
            shown("<pre>\nfirst\nsecond\n</pre>", 30),
            ["<pre>", "first", "second", "</pre>"]
        );
    }

    #[test]
    fn code_blocks_keep_their_text_and_fences() {
        // Each line breaks to leave room for the indent the card gives code.
        assert_eq!(
            shown("```\n0123456789abcdef\n```", 12),
            ["|0123456789", "|abcdef"]
        );
        assert_eq!(shown("~~~\n`x` and **y**\n~~~", 20), ["|`x` and **y**"]);
        assert_eq!(
            shown("````\n```\nin\n````\nout", 20),
            ["|```", "|in", "", "out"]
        );
        // A fence indented four spaces is the block's text.
        assert_eq!(
            shown("```py\ns = \"\"\"\n    ```\n\"\"\"\n```\nafter", 30),
            ["|s = \"\"\"", "|    ```", "|\"\"\"", "", "after"]
        );
    }
}
