//! Breaks shaped text into lines and positions their content.
//!
//! The rules for tab stops, line heights and justification with shrinking are
//! ported from LibreOffice Writer (MPL-2.0): `SwTextFormatter::NewTabPortion`
//! in `sw/source/core/text/txttab.cxx`, `SwTextFormatter::CalcRealHeight` in
//! `itrform2.cxx`, `SwLineLayout::CalcLine` in `porlay.cxx` and
//! `SwTextPortion::Format_` in `portxt.cxx`.

use std::ops::Range;
use std::rc::Rc;

use folio_core::Twips;
use folio_core::drawing::WrapSide;
use folio_core::word::{
    Alignment, Color, Hyphenation, LineSpacing, Rgb, TabAlign, TabStops, Underline,
};

use crate::display::{Area, Glyph, GlyphRun, Item};
use crate::shape::{Atom, AtomKind, SOFT_HYPHEN, ShapedText};

/// Narrowest space, relative to its natural width, that justification in
/// documents of Word 2013 and later may use to fit another word.
const MIN_SPACE: f32 = 0.75;

/// Narrowest space beside an object that text on its larger side only uses
/// (`TEXT_MIN` in `sw/source/core/text/txtfly.cxx`).
const MIN_LARGEST: f32 = 1134.0;

/// Widest object that such text still flows around on both sides
/// (`FRAME_MAX` in the same file).
const MAX_BETWEEN: f32 = 850.0;

/// Narrowest space for text on both sides of an object (`MINLAY`).
pub(crate) const MIN_BESIDE: f32 = 23.0;

/// The same for tables (`TEXT_MIN_SMALL` in `sw/source/core/inc/txtfly.hxx`).
pub(crate) const MIN_BESIDE_TABLE: f32 = 300.0;

/// An area that text flows around, relative to the left edge of the column
/// and the top of the first line.
#[derive(Clone, Debug)]
pub(crate) struct Obstacle {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    /// Where text goes; `None` for only above and below.
    pub side: Option<WrapSide>,
    /// Text goes below unless one side has at least this much room.
    pub least: f32,
    pub contour: Option<Contour>,
}

/// An outline that text follows more closely than the box around it.
#[derive(Clone, Debug)]
pub(crate) struct Contour {
    pub points: Rc<[[f32; 2]]>,
    /// Where the points count from.
    pub origin: [f32; 2],
    /// Space at the left and at the right.
    pub margins: [f32; 2],
}

impl Obstacle {
    pub fn shifted(mut self, dx: f32, dy: f32) -> Self {
        self.left += dx;
        self.right += dx;
        self.top += dy;
        self.bottom += dy;
        if let Some(contour) = &mut self.contour {
            contour.origin[0] += dx;
            contour.origin[1] += dy;
        }
        self
    }

    /// Left and right end of the part between two heights.
    fn extent(&self, top: f32, bottom: f32) -> Option<(f32, f32)> {
        if self.top >= bottom || self.bottom <= top {
            return None;
        }
        let Some(contour) = &self.contour else {
            return Some((self.left, self.right));
        };
        let [x, y] = contour.origin;
        let (top, bottom) = (top - y, bottom - y);
        let next = contour.points.iter().cycle().skip(1);
        let mut out = (f32::MAX, f32::MIN);
        for (a, b) in contour.points.iter().zip(next) {
            if a[1].max(b[1]) < top || a[1].min(b[1]) > bottom {
                continue;
            }
            for (end, other) in [(a, b), (b, a)] {
                // The end itself, or where the edge enters the strip.
                let at = end[1].clamp(top, bottom);
                let part = match other[1] == end[1] {
                    true => 0.0,
                    false => (at - end[1]) / (other[1] - end[1]),
                };
                let x = end[0] + part * (other[0] - end[0]);
                out = (out.0.min(x), out.1.max(x));
            }
        }
        let [left, right] = contour.margins;
        (out.0 <= out.1).then_some((x + out.0 - left, x + out.1 + right))
    }
}

/// Paragraph formatting that affects lines. Positions count from the start
/// edge of the column.
#[derive(Clone, Copy)]
pub(crate) struct LineFormat<'a> {
    pub column: f32,
    pub start: f32,
    pub end: f32,
    pub first_line: f32,
    pub alignment: Alignment,
    /// Which part of a list label is at the start of the first line.
    pub label_alignment: Alignment,
    pub spacing: LineSpacing,
    pub tabs: &'a TabStops,
    pub default_tab: f32,
    pub compatibility_mode: u32,
    pub rtl: bool,
    /// Distance that line heights are multiples of.
    pub grid: Option<i32>,
    /// Ascent and height of the paragraph mark.
    pub mark: (i32, i32),
    /// Background that automatic text colour contrasts with.
    pub background: Option<Rgb>,
    /// Whether a decimal tab stop aligns lines without a tab character.
    pub in_table: bool,
    /// Character that decimal tab stops align.
    pub decimal_symbol: char,
    /// Whether justification leaves out lines that end with a break.
    pub no_justify_before_break: bool,
    /// How words without hyphens of their own are divided.
    pub hyphenation: Option<Hyphenation>,
    /// Whether text that does not fit can go elsewhere, so that no word has to
    /// be divided anywhere.
    pub partial: bool,
}

impl<'a> LineFormat<'a> {
    /// For one line of any length.
    pub fn single(tabs: &'a TabStops, mark: (i32, i32)) -> Self {
        Self {
            column: 1e9,
            start: 0.0,
            end: 0.0,
            first_line: 0.0,
            alignment: Alignment::Start,
            label_alignment: Alignment::Start,
            spacing: LineSpacing::Multiple(240),
            tabs,
            default_tab: 720.0,
            compatibility_mode: 15,
            rtl: false,
            grid: None,
            mark,
            background: None,
            in_table: false,
            decimal_symbol: '.',
            no_justify_before_break: false,
            hyphenation: None,
            partial: false,
        }
    }
}

/// A finished line. Item positions are relative to the column and line top.
pub(crate) struct Line {
    pub height: i32,
    /// Space that proportional line spacing adds below a paragraph's last line.
    pub trailing: i32,
    /// Space above the text that disappears at the top of a page.
    pub leading: i32,
    pub items: Vec<Item>,
    /// Width that the text needs, from the start edge of the column.
    pub extent: f32,
    /// Notes that the line refers to.
    pub notes: Vec<usize>,
    /// Whether an object made the line narrower or moved it down.
    pub displaced: bool,
}

/// A share of a line height, limited to several times the highest page because
/// damaged documents ask for more than sums of 32 bits can hold.
fn percent_of(percent: i32, height: i32) -> i32 {
    let limit = 0x2_0000;
    (i64::from(percent) * i64::from(height) / 100).clamp(-limit, limit) as i32
}

/// Stands for the atom of a tab that no character in the text asks for.
const LINE_START: usize = usize::MAX;

/// A tab at its final width.
#[derive(Clone, Copy)]
struct SetTab {
    atom: usize,
    width: f32,
    leader: Option<char>,
}

/// A centre, end or decimal tab whose width depends on the text after it.
struct PendingTab {
    atom: usize,
    from: f32,
    stop: f32,
    align: TabAlign,
    leader: Option<char>,
    width: f32,
    before_decimal: Option<f32>,
}

impl PendingTab {
    fn gap(&self) -> f32 {
        let aligned = match self.align {
            TabAlign::Center => self.width / 2.0,
            TabAlign::Decimal => self.before_decimal.unwrap_or(self.width),
            _ => self.width,
        };
        (self.stop - self.from - aligned).max(0.0)
    }
}

/// Position while walking along a line.
struct Cursor {
    x: f32,
    limit: f32,
    pending: Option<PendingTab>,
    /// Tabs passed so far.
    tabs: Vec<SetTab>,
    decimal_symbol: char,
}

impl Cursor {
    fn position(&self) -> f32 {
        match &self.pending {
            Some(tab) => tab.from + tab.gap() + tab.width,
            None => self.x,
        }
    }

    fn settle(&mut self) {
        self.x = self.position();
        if let Some(tab) = self.pending.take() {
            self.tabs.push(SetTab {
                atom: tab.atom,
                width: tab.gap(),
                leader: tab.leader,
            });
        }
    }

    fn advance(&mut self, atom: &Atom, text: &str) {
        match &mut self.pending {
            Some(tab) => {
                if tab.before_decimal.is_none()
                    && text[atom.text.clone()].starts_with(self.decimal_symbol)
                {
                    tab.before_decimal = Some(tab.width);
                }
                tab.width += atom.width;
            }
            None => self.x += atom.width,
        }
    }
}

/// Room for a line beside or below obstacles.
struct Room {
    /// How far the line moves down.
    skip: f32,
    /// How far it has to move for more room.
    next: f32,
    /// Start and end of the free parts; empty if the whole width is free.
    gaps: Vec<(f32, f32)>,
}

struct Measured {
    atoms: Range<usize>,
    tabs: Vec<SetTab>,
    /// From the start of the line to the end of its last visible atom.
    width: f32,
    /// End of the atoms before trailing blanks.
    visible_end: usize,
    /// Blanks that justification can stretch.
    spaces: usize,
    space_width: f32,
    limit: f32,
}

pub(crate) fn break_lines(
    shaped: &ShapedText,
    format: &LineFormat,
    obstacles: &[Obstacle],
) -> Vec<Line> {
    let mut lines: Vec<Line> = Vec::new();
    let mut start = 0;
    let mut top = 0.0;
    // Lines in a row that end with an automatic hyphen.
    let mut hyphens = 0;
    let label_shift = match format.label_alignment {
        Alignment::End => shaped.label_width,
        Alignment::Center => shaped.label_width / 2.0,
        _ => 0.0,
    };
    loop {
        let first = lines.is_empty();
        let from = match first {
            true => format.start + format.first_line - label_shift,
            false => format.start,
        };
        // The room beside objects depends on the height of the line, which
        // is known only once the line is filled.
        let mut height = lines.last().map_or(format.mark.1, |line| line.height) as f32;
        let mut attempt = 0;
        let mut skip = 0.0;
        let (mut line, end) = loop {
            let room = format.beside(obstacles, from, top, height, skip);
            skip = room.skip;
            let own = LineFormat {
                hyphenation: format
                    .hyphenation
                    .filter(|rule| rule.max_lines == 0 || hyphens < rule.max_lines),
                ..*format
            };
            // Parts of the line between objects, each with its text.
            let mut parts = Vec::new();
            let mut end = start;
            if room.gaps.is_empty() {
                let measured = own.next_line(shaped, start, from);
                end = measured.atoms.end;
                parts.push((own, measured, from));
            }
            for (low, high) in &room.gaps {
                let part = LineFormat {
                    start: own.start.max(*low),
                    end: own.end.max(own.column - high),
                    partial: true,
                    ..own
                };
                let from = if *low <= from { from } else { part.start };
                let measured = part.next_line(shaped, end, from);
                if measured.atoms.is_empty() && start < shaped.atoms.len() {
                    continue;
                }
                end = measured.atoms.end;
                parts.push((part, measured, from));
                let done = shaped.atoms[..end].last();
                if end == shaped.atoms.len()
                    || done.is_some_and(|atom| matches!(atom.kind, AtomKind::Break(_)))
                {
                    break;
                }
            }
            if parts.is_empty() {
                skip = room.next;
                continue;
            }
            let last = end == shaped.atoms.len();
            let (line_height, baseline, trailing) = format.height(shaped, start..end, first, last);
            attempt += 1;
            if line_height as f32 > height && attempt < 3 && !obstacles.is_empty() {
                height = line_height as f32;
                continue;
            }
            let mut line = Line {
                height: line_height + skip as i32,
                trailing,
                leading: if first { 0 } else { trailing },
                items: Vec::new(),
                extent: from,
                notes: Vec::new(),
                displaced: skip > 0.0 || !room.gaps.is_empty(),
            };
            for (part, measured, from) in &parts {
                let last = measured.atoms.end == shaped.atoms.len();
                part.build(shaped, measured, *from, baseline, last, &mut line);
            }
            for item in &mut line.items {
                item.translate(0.0, skip);
            }
            break (line, end);
        };
        if end > start && matches!(shaped.atoms[end - 1].kind, AtomKind::Break(true)) {
            let bottom = obstacles.iter().map(|o| o.bottom).fold(0.0, f32::max);
            line.height = line.height.max((bottom - top).ceil() as i32);
        }
        top += line.height as f32;
        let text_end = shaped.atoms[..end].last().map_or(0, |atom| atom.text.end);
        let text_start = shaped.atoms[..start].last().map_or(0, |atom| atom.text.end);
        let own = |(at, _): &&(usize, usize)| {
            *at <= text_end && (*at > text_start || first)
                || end == shaped.atoms.len() && *at > text_end
        };
        line.notes = shaped
            .notes
            .iter()
            .filter(own)
            .map(|(_, note)| *note)
            .collect();
        lines.push(line);
        let forced = end > start && matches!(shaped.atoms[end - 1].kind, AtomKind::Break(_));
        // A break at the very end opens an empty line.
        if end == shaped.atoms.len() && !forced {
            return lines;
        }
        let hyphenated = matches!(shaped.atoms[end - 1].kind, AtomKind::AutoHyphen(..));
        hyphens = if hyphenated { hyphens + 1 } else { 0 };
        start = end;
    }
}

impl LineFormat<'_> {
    /// Finds room for a line next to or below obstacles, at least `skip`
    /// further down.
    fn beside(
        &self,
        obstacles: &[Obstacle],
        from: f32,
        top: f32,
        height: f32,
        mut skip: f32,
    ) -> Room {
        let (low, high) = (from.min(self.start), self.column - self.end);
        // A column can be narrower than what an object must leave free.
        let narrow = |least: f32| least.min(high - low);
        loop {
            let y = top + skip;
            let mut blocked = Vec::new();
            let mut least = MIN_BESIDE;
            let mut next = f32::INFINITY;
            for obstacle in obstacles {
                let Some((left, right)) = obstacle.extent(y, y + height) else {
                    continue;
                };
                let (mut left, mut right) = match self.rtl {
                    true => (self.column - right, self.column - left),
                    false => (left, right),
                };
                if left >= high || right <= low {
                    continue;
                }
                let (before, after) = (left - low, high - right);
                let (keep_before, keep_after) = match obstacle.side {
                    None => (false, false),
                    Some(WrapSide::Both) => (true, true),
                    Some(WrapSide::Left) => (!self.rtl, self.rtl),
                    Some(WrapSide::Right) => (self.rtl, !self.rtl),
                    Some(WrapSide::Largest) => {
                        let both = right - left <= MAX_BETWEEN;
                        let least = narrow(MIN_LARGEST);
                        (
                            before >= least && (both || before >= after),
                            after >= least && (both || before < after),
                        )
                    }
                };
                if !keep_before {
                    left = f32::MIN;
                }
                if !keep_after {
                    right = f32::MAX;
                }
                blocked.push((left, right));
                least = least.max(obstacle.least);
                next = next.min(match obstacle.contour {
                    Some(_) => obstacle.bottom.min(y + height.max(60.0)),
                    None => obstacle.bottom,
                });
            }
            let mut room = Room {
                skip,
                next: (next - top).ceil().max(skip + 1.0),
                gaps: Vec::new(),
            };
            if blocked.is_empty() {
                return room;
            }
            blocked.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut at = low;
            for (left, right) in blocked {
                if left - at >= narrow(MIN_BESIDE) {
                    room.gaps.push((at, left));
                }
                at = at.max(right);
            }
            if high - at >= narrow(MIN_BESIDE) {
                room.gaps.push((at, high));
            }
            let enough = |(left, right): &(f32, f32)| right - left >= narrow(least);
            if room.gaps.iter().any(enough) {
                return room;
            }
            skip = room.next;
        }
    }

    /// Finds the atoms of the line that begins with `start`.
    fn next_line(&self, shaped: &ShapedText, start: usize, from: f32) -> Measured {
        let limit = self.column - self.end;
        let natural = {
            let end = self.fit(shaped, start, from, limit);
            self.measure(shaped, start..end, from)
        };
        let shrinks = self.compatibility_mode >= 15
            && matches!(self.alignment, Alignment::Justify | Alignment::Distribute)
            && natural.tabs.is_empty()
            && natural.spaces > 0
            && natural.atoms.end < shaped.atoms.len();
        if !shrinks {
            return natural;
        }

        let space = natural.space_width;
        let slack = space * (1.0 - MIN_SPACE) * (natural.spaces + 1) as f32;
        let whole_words = Self {
            hyphenation: None,
            ..*self
        };
        let end = whole_words.fit(shaped, start, from, limit + slack);
        if end <= natural.atoms.end {
            return natural;
        }
        let shrunk = self.measure(shaped, start..end, from);
        let available = limit - from;
        let shrunk_space = space - (shrunk.width - available) / shrunk.spaces.max(1) as f32;
        let expanded_space = space + (available - natural.width) / natural.spaces as f32;
        // Shrinking looks worse than expanding, so expansion counts less.
        let expansion = 1.0 + (expanded_space - space) / 1.7 / space;
        match shrunk_space > 0.0 && expansion >= space / shrunk_space {
            true => shrunk,
            false => natural,
        }
    }

    /// The end of the longest line that starts at `start` and fits `limit`.
    fn fit(&self, shaped: &ShapedText, start: usize, from: f32, limit: f32) -> usize {
        let mut cursor = self.cursor(shaped, start, from, limit);
        let mut candidate = None;
        // The last place for an automatic hyphen after the candidate, and
        // where the candidate starts.
        let mut hyphen_at = None;
        let mut word_start = from;
        for (i, atom) in shaped.atoms.iter().enumerate().skip(start) {
            if i > start && atom.break_before {
                let (hyphen, automatic) = match shaped.atoms[i - 1].kind {
                    AtomKind::SoftHyphen(_, width) => (width, false),
                    AtomKind::AutoHyphen(_, width) => (width, true),
                    _ => (0.0, false),
                };
                // What comes before fits, apart from blanks, which may hang.
                if hyphen == 0.0 || fits(cursor.position() + hyphen, cursor.limit) {
                    if automatic {
                        hyphen_at = Some(i);
                    } else {
                        (candidate, hyphen_at) = (Some(i), None);
                        word_start = cursor.position();
                    }
                }
            }
            match atom.kind {
                AtomKind::Break(_) => return i + 1,
                AtomKind::Tab => {
                    let at_end = i + 1 == shaped.atoms.len();
                    if !self.tab(&mut cursor, i, i == start || at_end) {
                        return i;
                    }
                }
                AtomKind::Space(_) => cursor.advance(atom, &shaped.text),
                _ => {
                    cursor.advance(atom, &shaped.text);
                    if !fits(cursor.position(), cursor.limit) {
                        // A small gap is better than a divided word. The
                        // blank before the word counts as part of the text
                        // (`SwTextGuess::Guess`).
                        let zone = self.hyphenation.map(|rule| rule.zone.0 as f32);
                        if let (Some(zone), Some(hyphen_at)) = (zone, hyphen_at)
                            && (candidate.is_none()
                                || zone == 0.0
                                || word_start <= cursor.limit - zone)
                        {
                            return hyphen_at;
                        }
                        // A word wider than the line is divided anywhere.
                        return candidate.unwrap_or(match self.partial {
                            true => start,
                            false => i.max(start + 1),
                        });
                    }
                }
            }
        }
        shaped.atoms.len()
    }

    /// A cursor at the start of the line that begins with atom `start`.
    fn cursor(&self, shaped: &ShapedText, start: usize, from: f32, limit: f32) -> Cursor {
        // In a table cell, a line without a tab uses the only stop if that
        // is a decimal one (`SwAutoTabDecimalPortion` in Writer).
        let mut stops = self.tabs.active().filter(|_| self.in_table);
        let starts_with_tab = matches!(
            shaped.atoms.get(start).map(|atom| &atom.kind),
            Some(AtomKind::Tab)
        );
        let pending = match (stops.next(), stops.next()) {
            (Some(stop), None) if stop.align == TabAlign::Decimal && !starts_with_tab => {
                Some(PendingTab {
                    atom: LINE_START,
                    from,
                    stop: stop.position.0 as f32,
                    align: TabAlign::Decimal,
                    leader: None,
                    width: 0.0,
                    before_decimal: None,
                })
            }
            _ => None,
        };
        Cursor {
            x: from,
            limit,
            pending,
            tabs: Vec::new(),
            decimal_symbol: self.decimal_symbol,
        }
    }

    /// Moves the cursor over a tab. Returns false when the tab belongs on the
    /// next line; `must_fit` keeps it on this one.
    fn tab(&self, cursor: &mut Cursor, atom: usize, must_fit: bool) -> bool {
        cursor.settle();
        let x = cursor.x;
        let old_word = self.compatibility_mode < 15;
        let custom = self
            .tabs
            .active()
            .find(|stop| stop.position.0 as f32 > x)
            .copied();
        let mut leader = custom.and_then(|stop| stop.leader);
        let mut align = custom.map_or(TabAlign::Start, |stop| stop.align);
        let mut stop = match custom {
            Some(custom) => custom.position.0 as f32,
            None => (x / self.default_tab).floor().max(0.0) * self.default_tab + self.default_tab,
        };
        // The start indent is a stop for text in a hanging indent.
        if x < self.start && stop > self.start || (custom.is_none() && x < self.start) {
            stop = self.start;
            align = TabAlign::Start;
            leader = None;
        }
        if stop > cursor.limit && custom.is_some() {
            if align != TabAlign::Start {
                align = TabAlign::End;
            }
            if old_word {
                // Word 2010 and earlier let tabs reach into the margin.
                cursor.limit = stop;
            } else if align == TabAlign::End {
                stop = cursor.limit;
            } else if stop <= self.column {
                cursor.limit = self.column;
            }
        }
        if align != TabAlign::Start {
            cursor.pending = Some(PendingTab {
                atom,
                from: x,
                stop,
                align,
                leader,
                width: 0.0,
                before_decimal: None,
            });
            return x < cursor.limit || must_fit;
        }
        if stop >= cursor.limit && !(old_word && custom.is_some()) {
            if !must_fit {
                return false;
            }
            stop = cursor.limit.max(x);
        }
        cursor.tabs.push(SetTab {
            atom,
            width: stop - x,
            leader,
        });
        cursor.x = stop;
        true
    }

    fn measure(&self, shaped: &ShapedText, atoms: Range<usize>, from: f32) -> Measured {
        let is_blank = |atom: &Atom| matches!(atom.kind, AtomKind::Space(_) | AtomKind::Break(_));
        let line = &shaped.atoms[atoms.clone()];
        let visible = line.iter().rposition(|a| !is_blank(a)).map_or(0, |i| i + 1);
        let visible_end = atoms.start + visible;

        let mut cursor = self.cursor(shaped, atoms.start, from, self.column - self.end);
        let mut spaces = 0;
        let mut space_width = 0.0;
        for i in atoms.start..visible_end {
            let atom = &shaped.atoms[i];
            match atom.kind {
                AtomKind::Tab => {
                    self.tab(&mut cursor, i, true);
                    (spaces, space_width) = (0, 0.0);
                }
                _ => cursor.advance(atom, &shaped.text),
            }
            if stretches(atom, &shaped.text) {
                spaces += 1;
                space_width += atom.width;
            }
        }
        cursor.settle();
        let hyphen = match line[..visible].last().map(|atom| &atom.kind) {
            Some(AtomKind::SoftHyphen(_, width) | AtomKind::AutoHyphen(_, width))
                if atoms.end < shaped.atoms.len() =>
            {
                *width
            }
            _ => 0.0,
        };
        Measured {
            atoms,
            tabs: cursor.tabs,
            width: cursor.x + hyphen - from,
            visible_end,
            spaces,
            space_width: space_width / spaces.max(1) as f32,
            limit: cursor.limit,
        }
    }

    /// Height of a line and its baseline below the line's top.
    fn height(
        &self,
        shaped: &ShapedText,
        atoms: Range<usize>,
        first: bool,
        last: bool,
    ) -> (i32, i32, i32) {
        let mut ascent = 0;
        let mut descent = 0;
        let mut text_height = 0;
        let mut blank = (0, 0);
        for atom in &shaped.atoms[atoms] {
            let style = &shaped.styles[atom.style];
            match &atom.kind {
                AtomKind::Object(object) => ascent = ascent.max(object.height),
                AtomKind::Equation(piece) => {
                    ascent = ascent.max(style.ascent).max(piece.ascent);
                    descent = descent.max(style.height - style.ascent).max(piece.descent);
                    text_height = text_height.max(style.height);
                }
                AtomKind::Space(_) | AtomKind::Tab | AtomKind::Break(_) => {
                    blank = blank.max((style.ascent, style.height));
                }
                _ => {
                    ascent = ascent.max(style.ascent);
                    descent = descent.max(style.height - style.ascent);
                    text_height = text_height.max(style.height);
                }
            }
        }
        // Blanks count only when the line has nothing else.
        if ascent + descent == 0 {
            let (a, h) = match last || blank == (0, 0) {
                true => self.mark,
                false => blank,
            };
            (ascent, descent, text_height) = (a, h - a, h);
        }

        // A line with nothing but objects is at least as high as text, and
        // its proportional spacing follows the paragraph mark.
        if text_height == 0 {
            text_height = self.mark.1;
            descent = descent.max(text_height - ascent);
        }
        let height = ascent + descent;
        if let Some(pitch) = self.grid {
            return self.height_on_grid((ascent, height, text_height), pitch, first);
        }
        match self.spacing {
            LineSpacing::Exact(exact) => (exact.0, exact.0 * 4 / 5, 0),
            LineSpacing::AtLeast(least) => {
                let extra = (least.0 - height).max(0);
                (height + extra, ascent + extra, 0)
            }
            LineSpacing::Multiple(multiple) => {
                let percent = match (f64::from(multiple) / 2.4).round() as i32 {
                    0 => 100,
                    percent => percent.max(50),
                };
                let extra = percent_of(percent - 100, text_height);
                if extra < 0 {
                    let height = match first {
                        true => percent_of(percent, height),
                        false => height + extra,
                    }
                    .max(1);
                    (height, height * 4 / 5, 0)
                } else if first {
                    // The space above a first line belongs to the paragraph
                    // before it, so it is reported by that one's last line.
                    (height, ascent, extra)
                } else {
                    (height + extra, ascent + extra, extra)
                }
            }
        }
    }

    /// Height of a line in a document grid, which centres the text in as many
    /// grid lines as it needs (`SwTextFormatter::CalcRealHeight`).
    fn height_on_grid(
        &self,
        (ascent, natural, text_height): (i32, i32, i32),
        pitch: i32,
        first: bool,
    ) -> (i32, i32, i32) {
        let snapped = (natural + pitch - 1) / pitch * pitch;
        let height = match self.spacing {
            LineSpacing::Exact(exact) => exact.0,
            LineSpacing::AtLeast(Twips(0)) => natural,
            LineSpacing::AtLeast(least) => snapped.max(least.0),
            LineSpacing::Multiple(_) => snapped,
        };
        let baseline = ascent + (height - natural) / 2;
        let LineSpacing::Multiple(multiple) = self.spacing else {
            return (height, baseline, 0);
        };
        let more = ((f64::from(multiple) / 2.4).round() as i32 - 100).max(0);
        if first {
            return (height, baseline, percent_of(more, text_height));
        }
        let extra = percent_of(more, height);
        (height + extra, baseline + extra, extra)
    }

    fn build(
        &self,
        shaped: &ShapedText,
        measured: &Measured,
        from: f32,
        baseline: i32,
        last: bool,
        line: &mut Line,
    ) {
        let visible = measured.atoms.start..measured.visible_end;
        if visible.is_empty() {
            return;
        }

        let free = measured.limit - from - measured.width;
        let alignment = equation_alignment(shaped, visible.clone()).unwrap_or(self.alignment);
        let justify = match alignment {
            Alignment::Distribute => true,
            Alignment::Justify => {
                let ends_with_break = self.no_justify_before_break
                    && matches!(
                        shaped.atoms[measured.atoms.end - 1].kind,
                        AtomKind::Break(_)
                    );
                !last && !ends_with_break || free < 0.0
            }
            _ => false,
        };
        let mut stretch = 0.0;
        let mut offset = 0.0;
        if justify && measured.spaces > 0 {
            stretch = free / measured.spaces as f32;
        } else {
            offset = match alignment {
                Alignment::Center => free / 2.0,
                Alignment::End => free,
                _ => 0.0,
            };
            offset = offset.max(0.0);
        }
        let drawn_width = measured.width + stretch * measured.spaces as f32;
        let left = match self.rtl {
            true => self.column - from - offset - drawn_width,
            false => from + offset,
        };

        line.extent = line.extent.max(from + drawn_width);

        let last_tab = measured.tabs.last().map_or(0, |tab| tab.atom);
        let indent = measured.tabs.first().filter(|tab| tab.atom == LINE_START);
        let left = match self.rtl {
            true => left,
            false => left + indent.map_or(0.0, |tab| tab.width),
        };
        let mut painter = Painter {
            shaped,
            format: self,
            line,
            baseline: baseline as f32,
            x: left,
            run: None,
        };
        for i in visual_order(shaped, visible.clone(), self.rtl) {
            let atom = &shaped.atoms[i];
            let tab = measured.tabs.iter().find(|tab| tab.atom == i);
            let extra = match i > last_tab || measured.tabs.is_empty() {
                true if stretches(atom, &shaped.text) => stretch,
                _ => 0.0,
            };
            let ends_line = i + 1 == visible.end && !last;
            painter.atom(atom, tab.copied(), extra, ends_line);
        }
        painter.flush();
    }
}

/// Alignment of a line that belongs to an equation on lines of its own.
fn equation_alignment(shaped: &ShapedText, atoms: Range<usize>) -> Option<Alignment> {
    match &shaped.atoms.get(atoms.clone())? {
        [atom] => match &atom.kind {
            AtomKind::Equation(piece) => piece.alignment,
            _ => None,
        },
        _ => None,
    }
}

/// Compares in whole twips, as Writer does.
fn fits(position: f32, limit: f32) -> bool {
    position.round() <= limit.round()
}

fn stretches(atom: &Atom, text: &str) -> bool {
    matches!(atom.kind, AtomKind::Space(_)) || &text[atom.text.clone()] == "\u{A0}"
}

/// Automatic text colour on a background.
pub(crate) fn contrast(background: Option<Rgb>) -> Rgb {
    let Some(Rgb(r, g, b)) = background else {
        return Rgb(0, 0, 0);
    };
    // `Color::IsDark` in `tools/source/generic/color.cxx`.
    let linear = |c: u8| match f32::from(c) / 255.0 {
        c if c <= 0.04045 => c / 12.92,
        c => ((c + 0.055) / 1.055).powf(2.4),
    };
    let luminance = 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b);
    match luminance * 255.0 <= 87.0 {
        true => Rgb(255, 255, 255),
        false => Rgb(0, 0, 0),
    }
}

/// Orders atoms from left to right (rule L2 of the bidirectional algorithm).
fn visual_order(shaped: &ShapedText, atoms: Range<usize>, rtl: bool) -> Vec<usize> {
    let mut order: Vec<usize> = atoms.collect();
    let level = |i: usize| match shaped.atoms[i].kind {
        // Rule L1: separators take the paragraph direction.
        AtomKind::Tab => u8::from(rtl),
        _ => shaped.atoms[i].level.number(),
    };
    let highest = order.iter().map(|i| level(*i)).max().unwrap_or(0);
    for current in (1..=highest).rev() {
        let mut start = 0;
        while start < order.len() {
            let run = order[start..]
                .iter()
                .take_while(|i| level(**i) >= current)
                .count();
            order[start..start + run].reverse();
            start += run.max(1);
        }
    }
    order
}

/// Turns atoms into display items, joining those that look alike.
struct Painter<'a> {
    shaped: &'a ShapedText,
    format: &'a LineFormat<'a>,
    line: &'a mut Line,
    baseline: f32,
    x: f32,
    run: Option<(usize, GlyphRun)>,
}

impl Painter<'_> {
    fn atom(&mut self, atom: &Atom, tab: Option<SetTab>, stretch: f32, ends_line: bool) {
        match &atom.kind {
            AtomKind::Glyphs(glyphs) | AtomKind::Space(glyphs) => {
                self.glyphs(atom, glyphs.clone(), stretch);
                self.x += atom.width + stretch;
            }
            AtomKind::SoftHyphen(glyphs, width) if ends_line => {
                self.glyphs(atom, glyphs.clone(), 0.0);
                self.x += width;
            }
            AtomKind::AutoHyphen(glyphs, width) if ends_line => {
                self.flush();
                self.glyphs(atom, glyphs.clone(), 0.0);
                // The text has no such character.
                if let Some((_, run)) = &mut self.run {
                    run.text = SOFT_HYPHEN.to_string().into();
                }
                self.x += width;
            }
            AtomKind::SoftHyphen(..) | AtomKind::AutoHyphen(..) | AtomKind::Break(_) => {}
            AtomKind::Tab => {
                if let Some(tab) = tab {
                    self.tab(atom, tab);
                    self.x += tab.width;
                }
            }
            AtomKind::Object(object) => {
                self.flush();
                let area = Area {
                    x: self.x,
                    y: self.baseline - object.height as f32,
                    width: object.width as f32,
                    height: object.height as f32,
                };
                let items = object.items.iter().cloned().map(|mut item| {
                    item.translate(area.x, area.y);
                    item
                });
                self.line.items.extend(items);
                if let Some(link) = &self.shaped.styles[atom.style].link {
                    self.line.items.push(Item::Link(area, link.clone()));
                }
                self.x += area.width;
            }
            AtomKind::Equation(piece) => {
                self.flush();
                let items = piece.items.iter().cloned().map(|mut item| {
                    item.translate(self.x, self.baseline);
                    item
                });
                self.line.items.extend(items);
                if let Some(link) = &self.shaped.styles[atom.style].link {
                    let area = Area {
                        x: self.x,
                        y: self.baseline - piece.ascent as f32,
                        width: atom.width,
                        height: (piece.ascent + piece.descent) as f32,
                    };
                    self.line.items.push(Item::Link(area, link.clone()));
                }
                self.x += atom.width;
            }
        }
    }

    fn glyphs(&mut self, atom: &Atom, glyphs: Range<usize>, stretch: f32) {
        let joins =
            |(style, run): &(usize, GlyphRun)| *style == atom.style && run.font == atom.font;
        if !self.run.as_ref().is_some_and(joins) {
            self.flush();
            let style = &self.shaped.styles[atom.style];
            let run = GlyphRun {
                font: atom.font,
                size: style.size,
                color: self.color(atom.style),
                x: self.x,
                y: self.baseline - style.raise,
                text: self.shaped.text.clone(),
                glyphs: Vec::new(),
            };
            self.run = Some((atom.style, run));
        }
        if let Some((_, run)) = &mut self.run {
            run.glyphs.extend_from_slice(&self.shaped.glyphs[glyphs]);
            if let Some(glyph) = run.glyphs.last_mut() {
                glyph.advance += stretch / run.size.max(1.0);
            }
        }
    }

    fn color(&self, style: usize) -> Rgb {
        let style = &self.shaped.styles[style];
        match (style.color, style.background.or(self.format.background)) {
            (Color::Rgb(color), _) => color,
            (Color::Auto, background) => contrast(background),
        }
    }

    /// Emits the text collected so far with its decorations.
    fn flush(&mut self) {
        let Some((style, run)) = self.run.take() else {
            return;
        };
        let from = run.x;
        let color = run.color;
        self.decorate(style, from, Some(Item::Text(run)), color);
    }

    fn decorate(&mut self, style: usize, from: f32, content: Option<Item>, color: Rgb) {
        let style = &self.shaped.styles[style];
        let area = |y: f32, height: f32| Area {
            x: from,
            y,
            width: self.x - from,
            height,
        };
        let items = &mut self.line.items;
        let text_box = area(self.baseline - style.ascent as f32, style.height as f32);
        if let Some(background) = style.background {
            items.push(Item::Rect(text_box, background));
        }
        items.extend(content);
        let baseline = self.baseline - style.raise;
        let thickness = (style.size / 18.0).max(5.0);
        let below = baseline + style.size * 0.09;
        match style.underline {
            Underline::None => {}
            Underline::Single => items.push(Item::Rect(area(below, thickness), color)),
            Underline::Double => {
                let thin = thickness * 0.7;
                items.push(Item::Rect(area(below, thin), color));
                items.push(Item::Rect(area(below + thin * 2.0, thin), color));
            }
        }
        if style.strike {
            let y = baseline - style.size * 0.27;
            items.push(Item::Rect(area(y, thickness), color));
        }
        if let Some(link) = &style.link {
            items.push(Item::Link(text_box, link.clone()));
        }
    }

    fn tab(&mut self, atom: &Atom, tab: SetTab) {
        self.flush();
        let from = self.x;
        let color = self.color(atom.style);
        let size = self.shaped.styles[atom.style].size;
        let leader = tab.leader.and_then(|c| {
            let glyph = self.shaped.leaders.get(&(atom.style, c))?;
            let width = glyph.advance * size;
            // Underscores must join up, so one more is drawn.
            let count = (tab.width / width).floor() as usize + usize::from(c == '_');
            let glyphs = (0..count).map(|i| Glyph {
                text: i * c.len_utf8()..(i + 1) * c.len_utf8(),
                ..glyph.clone()
            });
            (width >= 1.0).then(|| {
                Item::Text(GlyphRun {
                    font: atom.font,
                    size,
                    color,
                    x: from,
                    y: self.baseline,
                    text: c.to_string().repeat(count).into(),
                    glyphs: glyphs.collect(),
                })
            })
        });
        self.x += tab.width;
        self.decorate(atom.style, from, leader, color);
        self.x = from;
    }
}
