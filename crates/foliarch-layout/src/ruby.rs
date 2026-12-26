//! Places small text above its base, as in the readings of Japanese words.
//!
//! The height, and the space that spreads the narrower text, follow
//! `SwRubyPortion` in LibreOffice's `sw/source/core/text/pormulti.cxx`
//! (MPL-2.0).

use foliarch_core::word::{Inline, Rgb, Ruby, RubyAlign, Run, RunProps, TabStops};
use foliarch_core::{Result, Twips};

use crate::display::Item;
use crate::flow::Flow;
use crate::lines::{LineFormat, break_lines};
use crate::math::{InlinePiece, Start};
use crate::shape::{FieldValues, Shaper, TextFlow};

/// What ruby takes from its paragraph.
#[derive(Clone, Copy)]
pub(crate) struct RubyFormat {
    /// Whether the characters stand upright in vertical lines.
    pub upright: bool,
    pub rtl: bool,
    /// Whether external leading adds to line heights.
    pub leading: bool,
    /// Whether the document grid decides line heights.
    pub grid: bool,
    /// Background that automatic text colour contrasts with.
    pub background: Option<Rgb>,
}

/// One line of text whose left end and baseline are at the origin.
#[derive(Default)]
struct Row {
    items: Vec<Item>,
    width: i32,
    ascent: i32,
    height: i32,
}

impl Flow<'_, '_> {
    /// Lays out ruby. `resolve` completes the formatting of a run.
    pub(crate) fn ruby(
        &mut self,
        ruby: &Ruby,
        format: RubyFormat,
        resolve: impl Fn(&Run) -> RunProps,
    ) -> Result<InlinePiece> {
        let shown = |runs: &[Run]| -> Vec<(Vec<Inline>, RunProps)> {
            let runs = runs.iter().map(|run| (run.content.clone(), resolve(run)));
            runs.filter(|(_, props)| props.hidden != Some(true))
                .collect()
        };
        let (base, text) = (shown(&ruby.base), shown(&ruby.text));
        let mut lower = self.ruby_row(&base, format)?;
        let mut upper = self.ruby_row(&text, format)?;
        let width = lower.width.max(upper.width);
        for (row, runs) in [(&mut lower, base), (&mut upper, text)] {
            if row.width < width && row.width > 0 {
                self.spread(row, runs, width, ruby.align, format)?;
            }
        }
        let raise = lower.ascent + upper.height - upper.ascent;
        for item in &mut upper.items {
            item.translate(0.0, -raise as f32);
        }
        lower.items.append(&mut upper.items);
        Ok(InlinePiece {
            width: width as f32,
            ascent: lower.ascent + upper.height,
            descent: lower.height - lower.ascent,
            items: lower.items,
            start: Start::Joined,
            spaced: true,
            alignment: None,
        })
    }

    /// Aligns the narrower row with the wider one.
    fn spread(
        &mut self,
        row: &mut Row,
        mut runs: Vec<(Vec<Inline>, RunProps)>,
        width: i32,
        align: RubyAlign,
        format: RubyFormat,
    ) -> Result<()> {
        let free = width - row.width;
        let characters = runs.iter().flat_map(|(content, _)| content);
        let characters = characters.map(|item| match item {
            Inline::Text(text) => text.chars().count() as i32,
            _ => 0,
        });
        let count: i32 = characters.sum();
        let gaps = match align {
            RubyAlign::DistributeLetters => count - 1,
            RubyAlign::DistributeSpace => count,
            _ => 0,
        };
        let mut offset = match (align, format.rtl) {
            (RubyAlign::Start, false) | (RubyAlign::End, true) => 0,
            (RubyAlign::Start, true) | (RubyAlign::End, false) => free,
            _ => free / 2,
        };
        if gaps > 0 {
            let gap = free / gaps;
            for (_, props) in &mut runs {
                let own = props.spacing.unwrap_or_default().0;
                props.spacing = Some(Twips(own + gap));
            }
            *row = self.ruby_row(&runs, format)?;
            offset = (free - gap * (count - 1)) / 2;
        }
        for item in &mut row.items {
            item.translate(offset as f32, 0.0);
        }
        Ok(())
    }

    fn ruby_row(&mut self, runs: &[(Vec<Inline>, RunProps)], format: RubyFormat) -> Result<Row> {
        let Some((_, first)) = runs.first() else {
            return Ok(Row::default());
        };
        let RubyFormat { leading, grid, .. } = format;
        let mut shaper = Shaper::new(&mut self.fonts, &mut self.diagnostics, leading, grid);
        let mark = shaper.line_height(first)?;
        for (content, props) in runs {
            shaper.push(content, props, None, FieldValues::default())?;
        }
        let tabs = TabStops::default();
        let shaped = shaper.finish(&TextFlow {
            rtl: format.rtl,
            tabs: &tabs,
            break_words: false,
            hyphenation: None,
            upright: format.upright,
            cells: None,
            hanging: false,
            spaced: [true; 2],
        })?;
        let line = LineFormat {
            background: format.background,
            ..LineFormat::single(&tabs, mark)
        };
        let mut row = Row::default();
        // Without a limit there is only one.
        for mut line in break_lines(&shaped, &line, &[]) {
            for item in &mut line.items {
                item.translate(0.0, -line.baseline as f32);
            }
            row = Row {
                items: line.items,
                width: line.extent.round() as i32,
                ascent: line.baseline,
                height: line.height,
            };
        }
        Ok(row)
    }
}
