//! How a sheet is printed.
//!
//! What records mean together follows `sc/source/filter/excel/xipage.cxx` in
//! LibreOffice (MPL-2.0).

use foliarch_art::bytes::{u16_at, u32_at};
use foliarch_core::Twips;
use foliarch_core::excel::{HEADER_SIDES, HeaderFacts, margin_text, paper};
use foliarch_core::sheet::{MarginText, PageMargins, PrintScale, PrintSetup};
use foliarch_core::{DiagnosticKind, Diagnostics};

use crate::record::Record;

/// Flags in the record with the size of the paper.
const ACROSS_FIRST: u16 = 1;
const IS_PORTRAIT: u16 = 2;
const IS_INCOMPLETE: u16 = 4;
const PRINTS_NOTES: u16 = 0x20;
const HAS_FIRST_PAGE: u16 = 0x80;

/// A number with 64 bits.
pub(crate) fn float_at(bytes: &[u8], at: usize) -> Option<f64> {
    let (low, high) = (u32_at(bytes, at)?, u32_at(bytes, at + 4)?);
    let value = f64::from_bits(u64::from(high) << 32 | u64::from(low));
    value.is_finite().then_some(value)
}

fn length(inches: f64) -> Twips {
    Twips((inches.clamp(0.0, 45.0) * 1440.0).round() as i32)
}

/// What is known about the pages of a sheet while its records are read.
pub(crate) struct Page {
    print: PrintSetup,
    /// Text of the headers and footers of odd, even and first pages.
    texts: [[String; 2]; 3],
    /// Pages across and down, and whether the sheet is made to fit on them.
    fit: [u16; 2],
    pub fits: bool,
}

impl Default for Page {
    fn default() -> Self {
        Self {
            print: PrintSetup {
                margins: [0.75, 1.0, 0.75, 1.0].map(length),
                header_margins: [length(0.5); 2],
                header_sides: Some(HEADER_SIDES),
                ..Default::default()
            },
            texts: Default::default(),
            fit: [1; 2],
            fits: false,
        }
    }
}

impl Page {
    /// The pages of a sheet that is a chart, which are wide.
    pub fn of_chart() -> Self {
        let mut page = Self::default();
        page.print.paper.reverse();
        page
    }

    /// Reads a record if it is about pages.
    pub fn read(&mut self, record: &Record, is_chart: bool, diagnostics: &mut Diagnostics) {
        let data = record.data;
        let is_set = u16_at(data, 0).unwrap_or(0) != 0;
        let print = &mut self.print;
        match record.id {
            0x14 | 0x15 => {
                let text = record.reader().text().unwrap_or_default();
                self.texts[0][usize::from(record.id - 0x14)] = text;
            }
            0x1A | 0x1B => {
                let count = usize::from(u16_at(data, 0).unwrap_or(0));
                let entries = data.get(2..).unwrap_or_default().as_chunks::<6>().0;
                let starts = entries.iter().take(count).filter_map(|e| u16_at(e, 0));
                let mut starts: Vec<u32> = starts.filter(|at| *at > 0).map(u32::from).collect();
                starts.sort_unstable();
                starts.dedup();
                match record.id {
                    0x1A => print.column_breaks = starts,
                    _ => print.row_breaks = starts,
                }
            }
            0x26..=0x29 => {
                if let Some(value) = float_at(data, 0) {
                    // Left, right, top and bottom.
                    print.margins[[0, 2, 1, 3][usize::from(record.id - 0x26)]] = length(value);
                }
            }
            0x2A => print.headings = is_set,
            0x2B => print.grid_lines = is_set,
            0x83 => print.centered[0] = is_set,
            0x84 => print.centered[1] = is_set,
            0xA1 => _ = self.setup(data, is_chart, diagnostics),
            0x89C => _ = self.other_texts(record),
            _ => {}
        }
    }

    fn setup(&mut self, data: &[u8], is_chart: bool, diagnostics: &mut Diagnostics) -> Option<()> {
        let word = |at| u16_at(data, at);
        let flags = word(10)?;
        let print = &mut self.print;
        self.fit = [word(6)?, word(8)?].map(|count| count.min(1000));
        print.across_first = flags & ACROSS_FIRST != 0;
        let first = u32::from(word(4)?);
        // The number is one with a sign.
        print.first_page =
            (flags & HAS_FIRST_PAGE != 0 && (1..0x8000).contains(&first)).then_some(first);
        for (margin, at) in print.header_margins.iter_mut().zip([16, 24]) {
            *margin = float_at(data, at).map_or(*margin, length);
        }
        if flags & PRINTS_NOTES != 0 && !is_chart {
            diagnostics.report(
                DiagnosticKind::Unsupported,
                "xls.comments",
                "comments that are printed were dropped",
            );
        }
        // Otherwise the settings are those of the printer.
        if flags & IS_INCOMPLETE == 0 {
            print.paper = paper(word(0)?.into()).unwrap_or(PrintSetup::default().paper);
            if flags & IS_PORTRAIT == 0 {
                print.paper.reverse();
            }
            if word(2)? > 0 {
                print.scale = PrintScale::Percent(word(2)?.clamp(10, 400));
            }
        }
        Some(())
    }

    /// Reads the texts of pages that differ, which only newer versions know.
    fn other_texts(&mut self, record: &Record) -> Option<()> {
        let mut reader = record.reader();
        reader.skip(28);
        let flags = reader.u16()?;
        if flags & 8 != 0 {
            self.print.header_sides = None;
        }
        let counts = [reader.u16()?, reader.u16()?, reader.u16()?, reader.u16()?];
        let mut texts = counts.map(|count| match count {
            0 => String::new(),
            _ => reader.text().unwrap_or_default(),
        });
        self.print.even = (flags & 1 != 0).then(PageMargins::default);
        self.print.first = (flags & 2 != 0).then(PageMargins::default);
        for (index, text) in texts.iter_mut().enumerate() {
            self.texts[1 + index / 2][index % 2] = std::mem::take(text);
        }
        Some(())
    }

    /// The settings with the headers and footers.
    pub fn finish(mut self, facts: &HeaderFacts, diagnostics: &mut Diagnostics) -> PrintSetup {
        if self.fits {
            let [across, down] = self.fit;
            self.print.scale = PrintScale::Fit { across, down };
        }
        let mut margins = |[header, footer]: &[String; 2]| {
            let mut read = |text: &str| match text.is_empty() {
                true => MarginText::default(),
                false => margin_text(text, facts, diagnostics),
            };
            PageMargins {
                header: read(header),
                footer: read(footer),
            }
        };
        let [odd, even, first] = &self.texts;
        self.print.odd = margins(odd);
        self.print.even = self.print.even.is_some().then(|| margins(even));
        self.print.first = self.print.first.is_some().then(|| margins(first));
        self.print
    }
}
