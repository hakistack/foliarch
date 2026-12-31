//! Writes what was read on pages as text and as HTML.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::ops::Range;

use foliarch_core::scan::{LineGap, Scan, ScanCell, ScanPage, ScanTable, TextLine, TextWord};

/// Words that are less sure are marked. On 140 pages with known text these were 2 to 4 of
/// 100 words, and half of the wrong ones were among them.
const DOUBTFUL: f32 = 0.9;

/// The text of the pages in reading order. Cells and other parts of a row are separated by
/// tabs, paragraphs by empty lines and pages by form feeds. A word that is divided at the
/// end of a line is joined.
pub fn scan_text(scan: &Scan) -> String {
    let words = Hyphens::new(scan);
    let mut out = String::new();
    for (index, page) in scan.pages.iter().enumerate() {
        if index > 0 {
            out.push('\u{C}');
        }
        let start = out.len();
        for part in parts(page, 0..page.lines.len()) {
            match part {
                Part::Lines(lines) => {
                    for (index, line) in lines.iter().enumerate() {
                        let gap = match line.gap {
                            _ if out.len() == start => "",
                            LineGap::Row => "\t",
                            LineGap::Line => "\n",
                            LineGap::Block => "\n\n",
                        };
                        let before = index.checked_sub(1).map(|index| &lines[index]);
                        if before.is_some_and(|before| words.joins(before, line)) {
                            // The hyphen; the rest of the word follows, then a new line.
                            let divided = out.trim_end_matches(HYPHENS).len();
                            out.truncate(divided);
                        } else {
                            out.push_str(gap);
                        }
                        write_words(&line.words, &mut out);
                    }
                }
                Part::Table(table) => {
                    if out.len() > start {
                        out.push_str("\n\n");
                    }
                    for row in 0..table.rows {
                        if row > 0 {
                            out.push('\n');
                        }
                        // A cell over several rows or columns stands in the first of them.
                        let cells = table.cells.iter().filter(|cell| cell.rows.start == row);
                        let mut column = 0;
                        for cell in cells {
                            while column < cell.columns.start {
                                out.push('\t');
                                column += 1;
                            }
                            words.write_cell(page, cell, &mut out, |word, out| {
                                out.push_str(word.text.trim());
                            });
                        }
                        out.extend(std::iter::repeat_n('\t', table.columns - 1 - column));
                    }
                }
            }
        }
        if out.len() > start {
            out.push('\n');
        }
    }
    out
}

fn write_words(words: &[TextWord], out: &mut String) {
    for (index, word) in words.iter().enumerate() {
        if index > 0 {
            out.push(' ');
        }
        out.push_str(&word.text);
    }
}

/// An HTML file with the text of the pages in reading order. It has the tables with their
/// joined cells, and marks words that the reader doubts; their title says how sure it is, in
/// percent. The header and footer of each page have elements of their own.
pub fn scan_html(scan: &Scan) -> String {
    let words = Hyphens::new(scan);
    let mut out = String::from("<!DOCTYPE html>\n<html");
    if let Some(language) = &scan.metadata.language {
        out.push_str(" lang=\"");
        escape(language, &mut out);
        out.push('"');
    }
    out.push_str(">\n<head>\n<meta charset=\"utf-8\">\n<title>");
    escape(scan.metadata.title.as_deref().unwrap_or_default(), &mut out);
    out.push_str("</title>\n<style>table { border-collapse: collapse } td { border: 1px solid; padding: 0.2em 0.4em } header, footer { color: #666 }</style>\n</head>\n<body>\n");
    for page in &scan.pages {
        out.push_str("<section>\n");
        let end = page.lines.len() - page.footer;
        for (name, lines) in [
            ("header", 0..page.header),
            ("", page.header..end),
            ("footer", end..page.lines.len()),
        ] {
            let is_named = !name.is_empty() && !lines.is_empty();
            if is_named {
                let _ = writeln!(out, "<{name}>");
            }
            words.write_html(page, lines, &mut out);
            if is_named {
                let _ = writeln!(out, "</{name}>");
            }
        }
        out.push_str("</section>\n");
    }
    out.push_str("</body>\n</html>\n");
    out
}

fn write_line(words: &[TextWord], is_divided: bool, out: &mut String) {
    for (index, word) in words.iter().enumerate() {
        if index > 0 {
            out.push(' ');
        }
        let text = match is_divided && index + 1 == words.len() {
            true => word.text.trim_end_matches(HYPHENS),
            false => &word.text,
        };
        write_word(word, text, out);
    }
}

fn write_word(word: &TextWord, text: &str, out: &mut String) {
    if word.confidence >= DOUBTFUL {
        return escape(text, out);
    }
    let percent = (word.confidence.max(0.0) * 100.0) as u32;
    let _ = write!(out, "<mark title=\"{percent}%\">");
    escape(text, out);
    out.push_str("</mark>");
}

fn escape(text: &str, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
}

/// Lines between tables, and tables.
enum Part<'a> {
    Lines(&'a [TextLine]),
    Table(&'a ScanTable),
}

/// What is in some lines of a page. No table goes on outside of them.
fn parts(page: &ScanPage, lines: Range<usize>) -> Vec<Part<'_>> {
    let mut out = Vec::new();
    let mut start = lines.start;
    let is_here = |table: &&ScanTable| lines.contains(&table.lines.start);
    for table in page.tables.iter().filter(is_here) {
        out.push(Part::Lines(&page.lines[start..table.lines.start]));
        out.push(Part::Table(table));
        start = table.lines.end;
    }
    out.push(Part::Lines(&page.lines[start..lines.end]));
    out.retain(|part| !matches!(part, Part::Lines([])));
    out
}

const HYPHENS: [char; 3] = ['-', '\u{ad}', '¬'];

/// Words of a document that have a hyphen where no line ends. They keep it when they are
/// divided there.
struct Hyphens(HashSet<String>);

impl Hyphens {
    fn new(scan: &Scan) -> Self {
        let lines = scan.pages.iter().flat_map(|page| &page.lines);
        let words = lines.flat_map(|line| &line.words);
        let words = words.map(|word| word.text.trim_matches(|c: char| !c.is_alphanumeric()));
        let words = words.filter(|word| word.contains('-'));
        Self(words.map(str::to_lowercase).collect())
    }

    /// Whether the last word of a line goes on in the next one, without a hyphen of its own.
    fn joins(&self, line: &TextLine, next: &TextLine) -> bool {
        let (Some(last), Some(first)) = (line.words.last(), next.words.first()) else {
            return false;
        };
        let start = last.text.trim_end_matches(HYPHENS);
        let whole = || {
            let whole = format!("{start}-{}", first.text).to_lowercase();
            whole
                .trim_matches(|c: char| !c.is_alphanumeric())
                .to_owned()
        };
        next.gap == LineGap::Line
            && start.len() < last.text.len()
            && start.ends_with(char::is_alphabetic)
            && first.text.starts_with(char::is_lowercase)
            && !self.0.contains(&whole())
    }

    /// Writes some lines of a page as paragraphs and tables.
    fn write_html(&self, page: &ScanPage, lines: Range<usize>, out: &mut String) {
        for part in parts(page, lines) {
            match part {
                Part::Lines(lines) => {
                    let paragraphs = lines.chunk_by(|_, next| next.gap != LineGap::Block);
                    for paragraph in paragraphs {
                        out.push_str("<p>");
                        for (index, line) in paragraph.iter().enumerate() {
                            let before = index.checked_sub(1).map(|index| &paragraph[index]);
                            let is_joined =
                                before.is_some_and(|line_before| self.joins(line_before, line));
                            out.push_str(match line.gap {
                                _ if index == 0 || is_joined => "",
                                LineGap::Row => "&emsp;",
                                _ => "<br>\n",
                            });
                            let next = paragraph.get(index + 1);
                            let is_divided = next.is_some_and(|next| self.joins(line, next));
                            write_line(&line.words, is_divided, out);
                        }
                        out.push_str("</p>\n");
                    }
                }
                Part::Table(table) => {
                    out.push_str("<table>\n");
                    for row in 0..table.rows {
                        out.push_str("<tr>");
                        for column in 0..table.columns {
                            let covers = |cell: &&ScanCell| {
                                cell.rows.contains(&row) && cell.columns.contains(&column)
                            };
                            let Some(cell) = table.cells.iter().find(covers) else {
                                out.push_str("<td></td>");
                                continue;
                            };
                            if (cell.rows.start, cell.columns.start) != (row, column) {
                                continue;
                            }
                            out.push_str("<td");
                            for (name, count) in [
                                ("rowspan", cell.rows.len()),
                                ("colspan", cell.columns.len()),
                            ] {
                                if count > 1 {
                                    let _ = write!(out, " {name}=\"{count}\"");
                                }
                            }
                            out.push('>');
                            self.write_cell(page, cell, out, |word, out| {
                                write_word(word, &word.text, out);
                            });
                            out.push_str("</td>");
                        }
                        out.push_str("</tr>\n");
                    }
                    out.push_str("</table>\n");
                }
            }
        }
    }

    /// Writes the lines of a cell as one.
    fn write_cell(
        &self,
        page: &ScanPage,
        cell: &ScanCell,
        out: &mut String,
        write: impl Fn(&TextWord, &mut String),
    ) {
        let lines = &page.lines[cell.lines.clone()];
        for (index, line) in lines.iter().enumerate() {
            let is_joined = |index: usize| {
                let next = lines.get(index + 1);
                next.is_some_and(|next| self.joins(&lines[index], next))
            };
            if index > 0 && !is_joined(index - 1) {
                out.push(' ');
            }
            for (at, word) in line.words.iter().enumerate() {
                if at > 0 {
                    out.push(' ');
                }
                if at + 1 == line.words.len() && is_joined(index) {
                    let text = word.text.trim_end_matches(HYPHENS).to_owned();
                    write(&TextWord { text, ..*word }, out);
                } else {
                    write(word, out);
                }
            }
        }
    }
}
