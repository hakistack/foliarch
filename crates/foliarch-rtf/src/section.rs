//! Settings of the document and of its sections.

use foliarch_core::Twips;
use foliarch_core::word::{
    BorderPages, CellAlign, GridCells, Hyphenation, LineNumberRestart, LineNumbers, NumberFormat,
    PageEndHyphen, PageGeometry, Section, SectionStart, Settings, TextColumn, TextDirection,
};

use crate::font::Tables;
use crate::format::{Line, length};

/// Where the numbers of notes start again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Restart {
    Never,
    Section,
    Page,
}

/// How the notes of one kind are numbered.
#[derive(Clone, Copy, Debug)]
pub(crate) struct NoteRule {
    pub format: NumberFormat,
    pub start: u32,
    pub restart: Restart,
}

impl NoteRule {
    /// Reads what follows `ftn` or `aftn` in a word.
    fn word(&mut self, name: &str, value: Option<i32>) -> bool {
        match name {
            "start" => self.start = value.unwrap_or(1).max(1) as u32,
            "rstcont" => self.restart = Restart::Never,
            "restart" | "rstsect" => self.restart = Restart::Section,
            "rstpg" => self.restart = Restart::Page,
            _ => {
                let Some(format) = name.strip_prefix('n').and_then(note_format) else {
                    return false;
                };
                self.format = format;
            }
        }
        true
    }
}

fn note_format(name: &str) -> Option<NumberFormat> {
    let number = match name {
        "ar" => 0,
        "ruc" => 1,
        "rlc" => 2,
        "auc" => 3,
        "alc" => 4,
        "chi" => 9,
        "chosung" => 25,
        "cnum" => 18,
        "dbnum" => 10,
        "dbnumd" => 11,
        "dbar" => 14,
        "ganada" => 24,
        "gbnum" => 26,
        "gbnumd" => 27,
        "gbnumk" => 28,
        "gbnuml" => 29,
        "zodiac" => 30,
        "zodiacd" => 31,
        "zodiacl" => 32,
        _ => return None,
    };
    NumberFormat::of_word(number)
}

/// How page numbers are written, by the end of the word for it.
pub(crate) fn page_format(name: &str) -> Option<NumberFormat> {
    let number = match name {
        "dec" => 0,
        "ucrm" => 1,
        "lcrm" => 2,
        "ucltr" => 3,
        "lcltr" => 4,
        "bidia" => 48,
        "bidib" => 46,
        "chosung" => 25,
        "cnum" => 18,
        "dbnum" => 10,
        "dbnumd" => 11,
        "decd" => 14,
        "ganada" => 24,
        "gbnum" => 26,
        "gbnumd" => 27,
        "gbnumk" => 28,
        "gbnuml" => 29,
        "zodiac" => 30,
        "zodiacd" => 31,
        "zodiacl" => 32,
        "hindia" => 49,
        "hindib" => 50,
        "hindic" => 51,
        "thaia" => 53,
        "thaib" => 54,
        "id" => 57,
        _ => return None,
    };
    NumberFormat::of_word(number)
}

/// What the words for the whole document say.
#[derive(Clone, Debug)]
pub(crate) struct DocumentState {
    pub settings: Settings,
    page: PageGeometry,
    gutter_at_top: bool,
    pub notes: [NoteRule; 2],
    /// Whether single lines at the edges of pages are avoided.
    pub widows: bool,
    hyphenates: bool,
    hyphenation: Hyphenation,
}

impl Default for DocumentState {
    fn default() -> Self {
        let note = NoteRule {
            format: NumberFormat::Decimal,
            start: 1,
            restart: Restart::Never,
        };
        Self {
            settings: Settings {
                // Word 2003, the last version with a format of its own that is
                // as rich as this one.
                compatibility_mode: 11,
                add_paragraph_spacing: true,
                split_page_break_and_mark: true,
                ..Default::default()
            },
            // The specification has other margins at the sides, but Word uses
            // these (`SectionPropertyMap` in LibreOffice).
            page: PageGeometry::default(),
            gutter_at_top: false,
            notes: [note; 2],
            widows: false,
            hyphenates: false,
            hyphenation: Hyphenation {
                zone: Twips(360),
                max_lines: 0,
                skip_capitals: false,
                at_page_end: PageEndHyphen::MovesWord,
            },
        }
    }
}

impl DocumentState {
    pub fn settings(&self) -> Settings {
        Settings {
            hyphenation: self.hyphenates.then_some(self.hyphenation),
            ..self.settings
        }
    }

    /// Reads a word, and tells whether it is one for documents.
    pub fn word(&mut self, name: &str, value: Option<i32>) -> bool {
        let is_on = value != Some(0);
        let number = value.unwrap_or(0);
        let side = Twips(number.clamp(144, 31_680));
        let settings = &mut self.settings;
        match name {
            "paperw" => self.page.width = side,
            "paperh" => self.page.height = side,
            "margl" => self.page.left = length(number.max(0)),
            "margr" => self.page.right = length(number.max(0)),
            "margt" => self.page.top = length(number),
            "margb" => self.page.bottom = length(number),
            "gutter" => self.page.gutter = length(number.max(0)),
            "gutterprl" => self.gutter_at_top = true,
            "margmirror" => settings.mirror_margins = is_on,
            "facingp" => settings.even_and_odd_headers = is_on,
            "deftab" if number > 0 => settings.default_tab = length(number),
            "widowctrl" => self.widows = true,
            "htmautsp" => settings.add_paragraph_spacing = false,
            // Word writes this to turn it off, against the specification
            // (`dispatchFlagValue` in LibreOffice).
            "spltpgpar" => settings.split_page_break_and_mark = false,
            "nocolbal" => settings.no_column_balance = true,
            "noextrasprl" | "nolead" => settings.no_leading = name == "nolead",
            "snaptogridincell" => settings.grid_in_tables = true,
            "aendnotes" => settings.endnotes_after_section = true,
            "aenddoc" => settings.endnotes_after_section = false,
            "hyphauto" => self.hyphenates = is_on,
            "hyphhotz" => self.hyphenation.zone = length(number.max(0)),
            "hyphconsec" => self.hyphenation.max_lines = number.max(0) as u32,
            "hyphcaps" => self.hyphenation.skip_capitals = !is_on,
            _ => {
                let [footnotes, endnotes] = &mut self.notes;
                return match name.strip_prefix("aftn") {
                    Some(rest) => endnotes.word(rest, value),
                    None => {
                        (name.strip_prefix("ftn")).is_some_and(|rest| footnotes.word(rest, value))
                    }
                };
            }
        }
        true
    }
}

/// What the words for a section say.
#[derive(Clone, Debug)]
pub(crate) struct SectionState {
    model: Section,
    /// Page size and margins that differ from those of the document: width,
    /// height, left, right, top, bottom and gutter.
    page: [Option<i32>; 7],
    pub notes: [Option<NoteRule>; 2],
    count: i32,
    gap: i32,
    columns: Vec<TextColumn>,
    column: usize,
    restarts: bool,
    start: u32,
    numbers: LineNumbers,
    /// Kind of the document grid, its lines and the space of its characters.
    grid: (u8, i32, i32),
    borders: [Option<Line>; 4],
    border: usize,
    border_options: i32,
    gutter_at_right: bool,
}

impl Default for SectionState {
    fn default() -> Self {
        Self {
            model: Section::default(),
            page: [None; 7],
            notes: [None; 2],
            count: 1,
            gap: 720,
            columns: Vec::new(),
            column: 0,
            restarts: false,
            start: 1,
            numbers: LineNumbers {
                every: 0,
                start: 1,
                distance: Twips::ZERO,
                restart: LineNumberRestart::Page,
            },
            grid: (0, 0, 0),
            borders: [None; 4],
            border: 0,
            border_options: 0,
            gutter_at_right: false,
        }
    }
}

impl SectionState {
    /// The section without its content.
    pub fn section(&self, document: &DocumentState, tables: &Tables) -> Section {
        let mut out = self.model.clone();
        let own = &self.page;
        let usual = &document.page;
        let side = |own: Option<i32>, usual| own.map_or(usual, |v| Twips(v.clamp(144, 31_680)));
        let margin = |own: Option<i32>, usual| own.map_or(usual, |v| length(v.max(0)));
        out.page = PageGeometry {
            width: side(own[0], usual.width),
            height: side(own[1], usual.height),
            left: margin(own[2], usual.left),
            right: margin(own[3], usual.right),
            top: own[4].map_or(usual.top, length),
            bottom: own[5].map_or(usual.bottom, length),
            gutter: margin(own[6], usual.gutter),
            ..out.page
        };
        let page = &mut out.page;
        if self.gutter_at_right {
            page.right += std::mem::take(&mut page.gutter);
        }
        if document.gutter_at_top {
            page.top += std::mem::take(&mut page.gutter);
        }
        let available = match out.direction {
            TextDirection::Horizontal => page.width.0 - page.left.0 - page.gutter.0 - page.right.0,
            _ => page.height.0 - page.top.0.abs() - page.bottom.0.abs(),
        };
        let mut columns = self.columns.clone();
        columns.truncate(self.count as usize);
        let is_complete = columns.len() == self.count as usize;
        let columns = is_complete.then(|| TextColumn::filling(&columns, available));
        out.columns = columns
            .flatten()
            .unwrap_or_else(|| TextColumn::equal(self.count, length(self.gap.max(0)), available));
        out.page_number_start = self.restarts.then_some(self.start);
        out.line_numbers = (self.numbers.every > 0).then(|| {
            let mut numbers = self.numbers;
            if numbers.distance <= Twips::ZERO {
                // LibreOffice's distance for "automatic".
                numbers.distance = Twips(283);
            }
            numbers
        });
        let (kind, pitch, space) = self.grid;
        if matches!(kind, 1..=3) {
            out.grid_pitch = Some(Twips(pitch)).filter(|pitch| (1..=31_680).contains(&pitch.0));
            // In 1/4096 of a point.
            let space = space / 4096 * 20 + space % 4096 * 20 / 4096;
            out.grid_cells = (kind != 1 && space != 0).then_some(GridCells {
                space: Twips(space.clamp(-1000, 31_680)),
                snaps: kind == 3,
            });
        }
        let [top, left, bottom, right] = self.borders.map(|line| line?.border(tables));
        let edges = &mut out.borders.edges;
        (edges.top, edges.start, edges.bottom, edges.end) = (top, left, bottom, right);
        out.borders.from_page = self.border_options >> 5 & 7 == 1;
        out.borders.pages = match self.border_options & 7 {
            1 => BorderPages::First,
            2 => BorderPages::NotFirst,
            _ => BorderPages::All,
        };
        out
    }

    pub fn border_word(&mut self, name: &str, value: Option<i32>) -> bool {
        let line = self.borders[self.border].get_or_insert_default();
        line.word(name, value)
    }

    fn own_column(&mut self) -> &mut TextColumn {
        let empty = TextColumn {
            width: Twips::ZERO,
            gap: Twips::ZERO,
        };
        if self.columns.len() <= self.column {
            self.columns.resize(self.column + 1, empty);
        }
        &mut self.columns[self.column]
    }

    /// Reads a word, and tells whether it is one for sections. `is_line` is set
    /// for one that starts a line.
    pub fn word(
        &mut self,
        name: &str,
        value: Option<i32>,
        document: &DocumentState,
        is_line: &mut bool,
    ) -> bool {
        let is_on = value != Some(0);
        let number = value.unwrap_or(0);
        let out = &mut self.model;
        match name {
            "sbknone" => out.start = SectionStart::Continuous,
            "sbkcol" | "sbkpage" => out.start = SectionStart::NextPage,
            "sbkeven" => out.start = SectionStart::EvenPage,
            "sbkodd" => out.start = SectionStart::OddPage,
            "titlepg" => out.title_page = is_on,
            "pgwsxn" => self.page[0] = value,
            "pghsxn" => self.page[1] = value,
            "marglsxn" => self.page[2] = value,
            "margrsxn" => self.page[3] = value,
            "margtsxn" => self.page[4] = value,
            "margbsxn" => self.page[5] = value,
            "guttersxn" => self.page[6] = value,
            "headery" => out.page.header = length(number.max(0)),
            "footery" => out.page.footer = length(number.max(0)),
            // Word allows 45 columns.
            "cols" => self.count = number.clamp(1, 45),
            "colsx" => self.gap = number,
            "colno" => self.column = number.clamp(1, 45) as usize - 1,
            "colw" => self.own_column().width = length(number.max(0)),
            "colsr" => self.own_column().gap = length(number.max(0)),
            "linebetcol" => out.column_line = is_on,
            "pgnstarts" => self.start = number.max(0) as u32,
            "pgnrestart" => self.restarts = true,
            "pgncont" => self.restarts = false,
            "vertalt" => out.align = CellAlign::Top,
            "vertalc" => out.align = CellAlign::Center,
            "vertalb" | "vertal" => out.align = CellAlign::Bottom,
            "linemod" => self.numbers.every = number.clamp(0, 100) as u32,
            "linex" => self.numbers.distance = length(number),
            "linestarts" => self.numbers.start = number.max(0) as u32,
            "linerestart" => self.numbers.restart = LineNumberRestart::Section,
            "lineppage" => self.numbers.restart = LineNumberRestart::Page,
            "linecont" => self.numbers.restart = LineNumberRestart::Never,
            "sectlinegrid" => self.grid.1 = number,
            "sectexpand" => self.grid.2 = number,
            "sectspecifyl" => self.grid.0 = 1,
            "sectspecifycl" => self.grid.0 = 2,
            "sectspecifygen" => self.grid.0 = 3,
            "sectdefaultcl" => self.grid.0 = 0,
            "stextflow" => {
                out.direction = match number {
                    1 | 5 => TextDirection::Upright,
                    _ => TextDirection::Horizontal,
                }
            }
            "rtlgutter" => self.gutter_at_right = true,
            "pgbrdrt" | "pgbrdrl" | "pgbrdrb" | "pgbrdrr" => {
                self.border = match name {
                    "pgbrdrt" => 0,
                    "pgbrdrl" => 1,
                    "pgbrdrb" => 2,
                    _ => 3,
                };
                self.borders[self.border] = Some(Line::default());
                *is_line = true;
            }
            "pgbrdropt" => self.border_options = number,
            _ => {
                if let Some(format) = name.strip_prefix("pgn").and_then(page_format) {
                    out.page_number_format = format;
                    return true;
                }
                let (kind, rest) = match (name.strip_prefix("saftn"), name.strip_prefix("sftn")) {
                    (Some(rest), _) => (1, rest),
                    (_, Some(rest)) => (0, rest),
                    _ => return false,
                };
                let mut rule = self.notes[kind].unwrap_or(document.notes[kind]);
                let is_known = rule.word(rest, value);
                if is_known {
                    self.notes[kind] = Some(rule);
                }
                return is_known;
            }
        }
        true
    }
}
