//! Breaks shaped text into lines and positions their content.
//!
//! The rules for tab stops, line heights and justification with shrinking are
//! ported from LibreOffice Writer (MPL-2.0): `SwTextFormatter::NewTabPortion`
//! in `sw/source/core/text/txttab.cxx`, `SwTextFormatter::CalcRealHeight` in
//! `itrform2.cxx`, `SwLineLayout::CalcLine` in `porlay.cxx` and
//! `SwTextPortion::Format_` in `portxt.cxx`.

use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use foliarch_core::Twips;
use foliarch_core::drawing::WrapSide;
use foliarch_core::word::{
    Alignment, Border, Color, EdgeTab, Hyphenation, LineAlign, LineSpacing, LinkTarget, Relief,
    Rgb, TabAlign, TabStops,
};

use crate::borders::{box_items, underline_items};
use crate::display::{Area, Glyph, GlyphRun, Group, Item, Tagged, TextMode};
use crate::shape::{Atom, AtomKind, SOFT_HYPHEN, ShapedText, TextStyle};
use crate::structure::ContentId;

/// How much of their width the spaces of a justified line give up to fit another
/// word in documents of Word 2013 and later.
const MAX_SHRINK: f32 = 0.25;

/// How much of that word, with the blanks before it, may be too wide for the
/// line: a fixed share and another that the spaces of the line divide. WordCraft
/// measured both in Word (`crates/layout/src/para/justify.rs`).
const WORD_SHARE: f32 = 0.3337;
const WORD_SHARE_PER_SPACE: f32 = 0.215;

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
    /// The box of the object, without the space around it.
    pub own: [f32; 4],
    pub is_table: bool,
}

/// A column that lines go on in.
#[derive(Clone, Debug)]
pub(crate) struct Turn {
    /// The first line there, counted from the start of the block.
    pub line: usize,
    /// Where that line starts, on the canvas.
    pub y: i32,
    /// Where the paper ends, unless there is text above so that the line can
    /// move to another column.
    pub paper: Option<i32>,
    /// What the text avoids, relative to the left edge of the first column.
    pub areas: Vec<Obstacle>,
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
    /// Everything to the right of a position.
    pub fn right_of(left: f32) -> Self {
        let [top, right, bottom] = [f32::MIN, f32::MAX, f32::MAX];
        Self {
            left,
            top,
            right,
            bottom,
            side: Some(WrapSide::Left),
            least: 0.0,
            contour: None,
            own: [left, top, right, bottom],
            is_table: false,
        }
    }

    /// Whether this is where a column ends, and no object.
    fn is_edge(&self) -> bool {
        self.right == f32::MAX
    }

    pub fn shifted(mut self, dx: f32, dy: f32) -> Self {
        self.left += dx;
        self.right += dx;
        self.top += dy;
        self.bottom += dy;
        for (edge, by) in self.own.iter_mut().zip([dx, dy, dx, dy]) {
            *edge += by;
        }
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
    /// How pieces of different height line up.
    pub align: LineAlign,
    pub tabs: &'a TabStops,
    pub default_tab: f32,
    /// Where the tab stops count from.
    pub tab_origin: f32,
    pub compatibility_mode: u32,
    /// Whether tab stops past the end of the line stand at its end, whatever the
    /// version.
    pub tabs_end_with_line: bool,
    /// Whether lines are as high as measured in Word, not as in Writer.
    pub word_lines: bool,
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
    /// Lines that never end with an automatic hyphen, where the first one has
    /// the number `number`.
    pub barred: &'a [usize],
    pub number: usize,
    /// The end of the whole line, if this is the part before or behind an
    /// object. Text that does not fit can then go elsewhere, so that no word
    /// has to be divided anywhere.
    pub partial: Option<f32>,
    /// Whether line spacing follows the rules of presentations.
    pub on_slide: bool,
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
            align: LineAlign::Baseline,
            tabs,
            default_tab: 720.0,
            tab_origin: 0.0,
            compatibility_mode: 15,
            tabs_end_with_line: false,
            word_lines: false,
            rtl: false,
            grid: None,
            mark,
            background: None,
            in_table: false,
            decimal_symbol: '.',
            no_justify_before_break: false,
            hyphenation: None,
            barred: &[],
            number: 0,
            partial: None,
            on_slide: false,
        }
    }
}

/// A finished line. Item positions are relative to the column and line top.
pub(crate) struct Line {
    pub height: i32,
    /// Distance from the top to the baseline.
    pub baseline: i32,
    /// Space that proportional line spacing adds below a paragraph's last line.
    pub trailing: i32,
    /// Space above the text that disappears at the top of a page.
    pub leading: i32,
    pub items: Vec<Item>,
    /// Width that the text needs, from the start edge of the column.
    pub extent: f32,
    /// Notes that the line refers to.
    pub notes: Vec<usize>,
    /// Whether it ends with an automatic hyphen.
    pub hyphenated: bool,
    /// How far objects moved the line down.
    pub skipped: i32,
    /// Whether an object made the line narrower or moved it down.
    pub displaced: bool,
    /// Whether the line has tracked changes.
    pub changed: bool,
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
                tab.width += atom.width + atom.gap;
            }
            None => self.x += atom.width + atom.gap,
        }
    }
}

/// Room for a line beside or below obstacles.
struct Room {
    /// How far the line moves down.
    skip: f32,
    /// How far it has to move for more room.
    next: f32,
    /// Start and end of the free parts; empty if no object is in the way.
    gaps: Vec<(f32, f32)>,
    /// By how much the column ends earlier than the one that the paragraph
    /// goes on in.
    cut: f32,
}

struct Measured {
    atoms: Range<usize>,
    tabs: Vec<SetTab>,
    /// From the start of the line to the end of its last visible atom.
    width: f32,
    /// End of the atoms before trailing blanks.
    visible_end: usize,
    /// Blanks that justification can stretch or shrink.
    spaces: usize,
    /// Shares of the space that justification adds.
    shares: usize,
    space_width: f32,
    limit: f32,
}

pub(crate) fn break_lines(shaped: &ShapedText, format: &LineFormat, turns: &[Turn]) -> Vec<Line> {
    let mut lines: Vec<Line> = Vec::new();
    let mut turns = turns.iter().peekable();
    let mut obstacles = Vec::new();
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
        let mut paper = None;
        while let Some(turn) = turns.next_if(|turn| turn.line <= format.number + lines.len()) {
            let dy = top - turn.y as f32;
            paper = turn.paper.map(|end| end as f32 + dy);
            let areas = turn.areas.iter().map(|area| area.clone().shifted(0.0, dy));
            obstacles = areas
                .filter(|area| area.bottom > top && area.bottom > area.top)
                .collect();
        }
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
            let room = format.beside(&obstacles, from, top, height, skip);
            if let Some(end) =
                paper.filter(|end| room.skip > 0.0 && top + room.skip + height > *end)
            {
                // An object that reaches past the end of the paper leaves no room
                // in any column, and text below it would be lost.
                obstacles.retain(|area| area.is_edge() || area.bottom + height <= end);
                (paper, skip) = (None, 0.0);
                continue;
            }
            skip = room.skip;
            let [before, after] = match format.rtl {
                true => [room.cut, 0.0],
                false => [0.0, room.cut],
            };
            let from = from + before;
            let own = LineFormat {
                start: format.start + before,
                end: format.end + after,
                hyphenation: format
                    .hyphenation
                    .filter(|rule| rule.max_lines == 0 || hyphens < rule.max_lines)
                    .filter(|_| !format.barred.contains(&(format.number + lines.len()))),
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
                    partial: Some(own.column - own.end),
                    ..own
                };
                let from = match *low <= from {
                    true => from,
                    // The indent of the first line counts from the object.
                    false if first && parts.is_empty() => part.start + own.first_line.max(0.0),
                    false => part.start,
                };
                let measured = part.next_line(shaped, end, from);
                if measured.atoms.is_empty() && start < shaped.atoms.len() {
                    continue;
                }
                end = measured.atoms.end;
                let jumped = measured.limit > *high + 1.0;
                parts.push((part, measured, from));
                let done = shaped.atoms[..end].last();
                if jumped
                    || end == shaped.atoms.len()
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
                baseline: baseline + skip as i32,
                trailing,
                leading: if first { 0 } else { trailing },
                items: Vec::new(),
                extent: from,
                notes: Vec::new(),
                hyphenated: false,
                skipped: skip as i32,
                displaced: skip > 0.0 || !room.gaps.is_empty(),
                changed: shaped.atoms[start..end]
                    .iter()
                    .any(|atom| shaped.styles[atom.style].changed),
            };
            let (ascent, natural, _) = format.natural_height(shaped, start..end, last);
            let level = Level {
                baseline: baseline as f32,
                top: (baseline - ascent) as f32,
                height: natural as f32,
            };
            for (part, measured, from) in &parts {
                let last = measured.atoms.end == shaped.atoms.len();
                part.build(shaped, measured, *from, level, last, &mut line);
            }
            for item in &mut line.items {
                item.translate(0.0, skip);
            }
            break (line, end);
        };
        if end > start && matches!(shaped.atoms[end - 1].kind, AtomKind::Break(true)) {
            let objects = obstacles.iter().filter(|area| !area.is_edge());
            let bottom = objects.map(|area| area.bottom).fold(0.0, f32::max);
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
        line.hyphenated = end < shaped.atoms.len()
            && end > start
            && matches!(shaped.atoms[end - 1].kind, AtomKind::AutoHyphen(..));
        hyphens = if line.hyphenated { hyphens + 1 } else { 0 };
        lines.push(line);
        let forced = end > start && matches!(shaped.atoms[end - 1].kind, AtomKind::Break(_));
        // A break at the very end opens an empty line.
        if end == shaped.atoms.len() && !forced {
            return lines;
        }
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
        loop {
            let y = top + skip;
            let edges = obstacles.iter().filter(|area| area.is_edge());
            let cut = edges
                .filter_map(|edge| edge.extent(y, y + height))
                .map(|(left, _)| self.column - left)
                .fold(0.0, f32::max);
            let (mut low, mut high) = (from.min(self.start), self.column - self.end);
            match self.rtl {
                true => low += cut,
                false => high -= cut,
            }
            // A column can be narrower than what an object must leave free.
            let narrow = |least: f32| least.min(high - low);
            let mut blocked = Vec::new();
            let mut least = MIN_BESIDE;
            let mut next = f32::INFINITY;
            for obstacle in obstacles.iter().filter(|area| !area.is_edge()) {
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
                cut,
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
            // A word that is divided anywhere has no room on any line.
            && shaped
                .atoms
                .get(natural.atoms.end)
                .is_some_and(|next| next.break_before)
            && shaped.atoms[natural.atoms.clone()]
                .last()
                .is_some_and(|last| !matches!(last.kind, AtomKind::Break(_)));
        if !shrinks {
            return natural;
        }

        // One more word, whole even if it was divided.
        let starts_word = |at: &usize| {
            let whole = |atom: &Atom| !matches!(atom.kind, AtomKind::AutoHyphen(..));
            shaped.atoms[*at].break_before && whole(&shaped.atoms[at - 1])
        };
        let mut after = natural.atoms.end + 1..shaped.atoms.len();
        let end = after.find(starts_word).unwrap_or(shaped.atoms.len());
        let shrunk = self.measure(shaped, start..end, from);
        let Some(word) = (start + 1..shrunk.visible_end).rfind(starts_word) else {
            return natural;
        };
        if shrunk.tabs.len() != natural.tabs.len() {
            return natural;
        }
        // The word together with the blanks before it.
        let word = shrunk.width - self.measure(shaped, start..word, from).width;
        let share = WORD_SHARE + WORD_SHARE_PER_SPACE / shrunk.spaces.max(1) as f32;
        let room = (shrunk.space_width * shrunk.spaces as f32 * MAX_SHRINK).min(word * share);
        match shrunk.width - (limit - from) <= room {
            true => shrunk,
            false => natural,
        }
    }

    /// Whether an atom is a blank that justification makes wider or narrower.
    /// Word leaves no-break spaces as they are.
    fn stretches(&self, atom: &Atom, text: &str) -> bool {
        matches!(atom.kind, AtomKind::Space(_))
            || !self.word_lines && &text[atom.text.clone()] == "\u{A0}"
    }

    /// Whether an atom ends the label of a list item on a slide, which stays on
    /// the line of the text and does not make it higher.
    fn is_label(&self, shaped: &ShapedText, atom: usize) -> bool {
        self.on_slide && matches!(shaped.atoms[atom].kind, AtomKind::Tab(Some(_)))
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
            if i > start && atom.break_before && !self.is_label(shaped, i - 1) {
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
                AtomKind::Tab(edge) => {
                    let at_end = i + 1 == shaped.atoms.len();
                    if !self.tab(&mut cursor, i, edge, i == start || at_end) {
                        return i;
                    }
                }
                AtomKind::Space(_) => cursor.advance(atom, &shaped.text),
                _ => {
                    cursor.advance(atom, &shaped.text);
                    if !fits(cursor.position() - atom.gap, cursor.limit) {
                        if atom.hangs
                            && fits(cursor.position() - atom.gap - atom.width, cursor.limit)
                            && let Some(end) = after_hanging(&shaped.atoms, i)
                        {
                            return end;
                        }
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
                            Some(_) => start,
                            None => i.max(start + 1),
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
            Some(AtomKind::Tab(_))
        );
        let pending = match (stops.next(), stops.next()) {
            (Some(stop), None) if stop.align == TabAlign::Decimal && !starts_with_tab => {
                Some(PendingTab {
                    atom: LINE_START,
                    from,
                    stop: self.tab_origin + stop.position.0 as f32,
                    align: TabAlign::Decimal,
                    leader: None,
                    width: 0.0,
                    before_decimal: None,
                })
            }
            _ => None,
        };
        Cursor {
            x: from + shaped.cut_edge(start),
            limit,
            pending,
            tabs: Vec::new(),
            decimal_symbol: self.decimal_symbol,
        }
    }

    /// Moves the cursor over a tab. Returns false when the tab belongs on the
    /// next line; `must_fit` keeps it on this one.
    fn tab(&self, cursor: &mut Cursor, atom: usize, edge: Option<EdgeTab>, must_fit: bool) -> bool {
        cursor.settle();
        let x = cursor.x;
        if let Some(edge) = edge {
            return self.edge_tab(cursor, atom, edge, must_fit);
        }
        let reaches_out = self.compatibility_mode < 15 && !self.tabs_end_with_line;
        let custom = self
            .tabs
            .active()
            .find(|stop| self.tab_origin + stop.position.0 as f32 > x)
            .copied();
        let mut leader = custom.and_then(|stop| stop.leader);
        let mut align = custom.map_or(TabAlign::Start, |stop| stop.align);
        let mut stop = match custom {
            Some(custom) => self.tab_origin + custom.position.0 as f32,
            None => {
                let passed = ((x - self.tab_origin) / self.default_tab).floor();
                self.tab_origin + (passed.max(0.0) + 1.0) * self.default_tab
            }
        };
        // The start indent is a stop for text in a hanging indent.
        if x < self.start && stop > self.start || (custom.is_none() && x < self.start) {
            stop = self.start;
            align = TabAlign::Start;
            leader = None;
        }
        if stop > cursor.limit && custom.is_some() {
            let in_margin = stop > self.column || self.tabs_end_with_line;
            if in_margin && align != TabAlign::Start {
                align = TabAlign::End;
            }
            if let Some(end) = self.partial.filter(|end| stop <= *end) {
                // The tab crosses the object, and the text goes on behind it.
                cursor.limit = end;
            } else if reaches_out {
                // Word 2010 and earlier let tabs reach into the margin.
                cursor.limit = stop;
            } else if !in_margin {
                cursor.limit = self.column;
            } else if align == TabAlign::End {
                stop = cursor.limit;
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
        // A stop at the very end of the column ends the line.
        let at_edge = stop == cursor.limit && stop >= self.column;
        if stop >= cursor.limit && !(custom.is_some() && (reaches_out || at_edge)) {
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

    /// The same for a tab to an edge or the middle of the column.
    fn edge_tab(&self, cursor: &mut Cursor, atom: usize, tab: EdgeTab, must_fit: bool) -> bool {
        let x = cursor.x;
        let (start, end) = match tab.indented {
            true => (self.start, self.column - self.end),
            false => (0.0, self.column),
        };
        let (stop, align) = match tab.align {
            Alignment::Center => ((start + end) / 2.0, TabAlign::Center),
            Alignment::End => (end, TabAlign::End),
            _ => {
                let least = tab.gap.map_or(start, |gap| x + gap.0 as f32);
                (start.max(least), TabAlign::Start)
            }
        };
        // On slides this separates a bullet from the text, which directly follows a
        // wide one.
        if x > stop && !must_fit && !self.on_slide {
            return false;
        }
        cursor.limit = cursor.limit.max(end);
        if align == TabAlign::Start {
            cursor.tabs.push(SetTab {
                atom,
                width: (stop - x).max(0.0),
                leader: tab.leader,
            });
            cursor.x = x.max(stop);
        } else {
            cursor.pending = Some(PendingTab {
                atom,
                from: x,
                stop,
                align,
                leader: tab.leader,
                width: 0.0,
                before_decimal: None,
            });
        }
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
        let mut shares = 0;
        for i in atoms.start..visible_end {
            let atom = &shaped.atoms[i];
            match atom.kind {
                AtomKind::Tab(edge) => {
                    self.tab(&mut cursor, i, edge, true);
                    (spaces, space_width, shares) = (0, 0.0, 0);
                }
                _ => cursor.advance(atom, &shaped.text),
            }
            if self.stretches(atom, &shaped.text) {
                spaces += 1;
                space_width += atom.width;
            }
            if i + 1 < visible_end {
                shares += usize::from(atom.shares);
            }
        }
        cursor.settle();
        let mut width = cursor.x - from;
        let mut hanging = 0.0;
        if let Some(last) = line[..visible].last() {
            width -= last.gap;
            let limit = cursor.limit - from;
            if last.hangs && !fits(width, limit) && fits(width - last.width, limit) {
                hanging = width - limit;
            }
        }
        let hyphen = match line[..visible].last().map(|atom| &atom.kind) {
            Some(AtomKind::SoftHyphen(_, width) | AtomKind::AutoHyphen(_, width))
                if atoms.end < shaped.atoms.len() =>
            {
                *width
            }
            _ => 0.0,
        };
        let cut_edge = match visible {
            0 => 0.0,
            _ => shaped.cut_edge(visible_end - 1),
        };
        Measured {
            atoms,
            tabs: cursor.tabs,
            width: width - hanging + hyphen + cut_edge,
            visible_end,
            spaces,
            shares,
            space_width: space_width / spaces.max(1) as f32,
            limit: cursor.limit,
        }
    }

    /// Ascent and height of what a line contains, and the height of its text.
    fn natural_height(
        &self,
        shaped: &ShapedText,
        atoms: Range<usize>,
        last: bool,
    ) -> (i32, i32, i32) {
        let mut ascent = 0;
        let mut descent = 0;
        let mut text_height = 0;
        let mut blank = (0, 0);
        let label = atoms.clone().find(|atom| self.is_label(shaped, *atom));
        let mut atoms = label.map_or(atoms.start, |label| label + 1)..atoms.end;
        // In Word, the label of a list item makes only the ascent higher.
        let mut label_ascent = 0;
        if self.word_lines && atoms.start < shaped.label_atoms {
            let text = shaped.label_atoms.min(atoms.end);
            for atom in &shaped.atoms[atoms.start..text] {
                if matches!(atom.kind, AtomKind::Glyphs(_)) {
                    label_ascent = label_ascent.max(shaped.styles[atom.style].ascent);
                }
            }
            atoms.start = text;
        }
        for atom in &shaped.atoms[atoms] {
            let style = &shaped.styles[atom.style];
            match &atom.kind {
                AtomKind::Object(object) => {
                    ascent = ascent.max(object.height + object.raise);
                    descent = descent.max(-object.raise);
                }
                AtomKind::Piece(piece) => {
                    ascent = ascent.max(style.ascent).max(piece.ascent);
                    descent = descent.max(style.height - style.ascent).max(piece.descent);
                    text_height = text_height.max(style.height);
                    // The space below a paragraph counts ruby, that between
                    // its lines does not (`SwLineLayout::MaxAscentDescent`).
                    if piece.spaced && last {
                        text_height = text_height.max(piece.ascent + piece.descent);
                    }
                }
                AtomKind::Space(_) | AtomKind::Tab(_) | AtomKind::Break(_) => {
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
        ascent = ascent.max(label_ascent);
        (ascent, ascent + descent, text_height)
    }

    /// Height of a line and its baseline below the line's top.
    fn height(
        &self,
        shaped: &ShapedText,
        atoms: Range<usize>,
        first: bool,
        last: bool,
    ) -> (i32, i32, i32) {
        let (ascent, height, text_height) = self.natural_height(shaped, atoms, last);
        if let Some(pitch) = self.grid {
            return self.height_on_grid((ascent, height, text_height), pitch, first);
        }
        if let LineSpacing::Leading(Twips(extra)) = self.spacing {
            return match first {
                true if self.on_slide => (height, ascent, 0),
                true => (height, ascent, extra),
                false => (height + extra, ascent + extra, extra),
            };
        }
        if self.on_slide {
            let (height, baseline) = self.height_on_slide(ascent, height);
            return (height, baseline, 0);
        }
        match self.spacing {
            LineSpacing::Leading(_) => (height, ascent, 0),
            LineSpacing::Exact(exact) => (exact.0, exact.0 / 5 * 4 + exact.0 % 5 * 4 / 5, 0),
            LineSpacing::AtLeast(least) => {
                let extra = (least.0 - height).max(0);
                (height + extra, ascent + extra, 0)
            }
            LineSpacing::Multiple(multiple @ 1..240) if self.word_lines => {
                let part = f64::from(multiple) / 240.0;
                let less = (f64::from(text_height) * (1.0 - part)).round() as i32;
                let ascent = (f64::from(ascent) * part).round() as i32;
                ((height - less).max(1), ascent, 0)
            }
            LineSpacing::Multiple(multiple) if self.word_lines && multiple > 0 => {
                let more = f64::from(multiple) / 240.0 - 1.0;
                let extra = (f64::from(text_height) * more).round().min(1e6) as i32;
                match first {
                    // The space above a first line belongs to the paragraph
                    // before it, so it is reported by that one's last line.
                    true => (height, ascent, extra),
                    false => (height + extra, ascent + extra, extra),
                }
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

    /// Height of a line on a slide and its baseline, where spacing also counts
    /// above the first line (`ImpEditEngine::CreateLines`).
    fn height_on_slide(&self, ascent: i32, natural: i32) -> (i32, i32) {
        let height = match self.spacing {
            LineSpacing::Exact(exact) => exact.0,
            LineSpacing::AtLeast(least) => natural.max(least.0),
            LineSpacing::Leading(_) => natural,
            LineSpacing::Multiple(multiple) => {
                let height = (f64::from(natural) * f64::from(multiple) / 240.0).round();
                let height = height.clamp(1.0, 1e6) as i32;
                if height < natural {
                    return (height, ascent.min(height * 4 / 5));
                }
                height
            }
        };
        (
            height,
            height.saturating_sub(natural).saturating_add(ascent),
        )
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
            LineSpacing::Multiple(_) | LineSpacing::Leading(_) => snapped,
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
        level: Level,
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
        // Lines grow between words and East Asian characters, but shrink only
        // between words.
        let grows = free > 0.0;
        let places = if grows {
            measured.shares
        } else {
            measured.spaces
        };
        if justify && places > 0 {
            stretch = free / places as f32;
        } else {
            offset = match alignment {
                Alignment::Center => free / 2.0,
                Alignment::End => free,
                _ => 0.0,
            };
            offset = offset.max(0.0);
        }
        let drawn_width = measured.width + stretch * places as f32;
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
        let order = visual_order(shaped, visible.clone(), self.rtl);
        let visual_start = order.first().copied().unwrap_or(visible.start);
        let mut painter = Painter {
            shaped,
            format: self,
            line,
            level,
            x: left + shaped.cut_edge(visual_start),
            run: None,
            framed: None,
        };
        let mut at_end = 0.0;
        for i in order {
            let atom = &shaped.atoms[i];
            let tab = measured.tabs.iter().find(|tab| tab.atom == i);
            let is_last = i + 1 == visible.end;
            let shares = match grows {
                _ if i <= last_tab && !measured.tabs.is_empty() => 0,
                true if !is_last => atom.shares,
                true => 0,
                false => u8::from(self.stretches(atom, &shaped.text)),
            };
            let gap = if is_last { 0.0 } else { atom.gap };
            let extra = stretch * f32::from(shares) + gap;
            let ends_line = i + 1 == visible.end && !last;
            painter.atom(atom, tab.copied(), extra, ends_line);
            at_end = shaped.cut_edge(i);
        }
        painter.flush();
        // Nobody sees the blank at which a line ends, but it keeps words apart when they are
        // read.
        let hidden = &shaped.atoms[visible.end..measured.atoms.end];
        if let Some(blank) = hidden.first() {
            painter.blank(blank);
        }
        painter.x += at_end;
        painter.close_box();
    }
}

/// Alignment of a line that belongs to an equation on lines of its own.
fn equation_alignment(shaped: &ShapedText, atoms: Range<usize>) -> Option<Alignment> {
    match &shaped.atoms.get(atoms.clone())? {
        [atom] => match &atom.kind {
            AtomKind::Piece(piece) => piece.alignment,
            _ => None,
        },
        _ => None,
    }
}

/// Where the line ends whose last visible atom hangs past its end, if a line
/// may end there.
fn after_hanging(atoms: &[Atom], hanging: usize) -> Option<usize> {
    let rest = &atoms[hanging + 1..];
    let blanks = rest
        .iter()
        .take_while(|atom| matches!(atom.kind, AtomKind::Space(_)));
    let next = hanging + 1 + blanks.count();
    match atoms.get(next) {
        Some(atom) if matches!(atom.kind, AtomKind::Break(_)) => Some(next + 1),
        Some(atom) => atom.break_before.then_some(next),
        None => Some(next),
    }
}

/// Compares in whole twips, as Writer does.
fn fits(position: f32, limit: f32) -> bool {
    position.round() <= limit.round()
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
        AtomKind::Tab(_) => u8::from(rtl),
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

/// Where a line puts its content.
#[derive(Clone, Copy)]
struct Level {
    baseline: f32,
    /// Top and height of the content.
    top: f32,
    height: f32,
}

/// A run whose glyphs are still being collected.
struct OpenRun {
    style: usize,
    /// Whether it consists of blanks that are not underlined.
    is_bare: bool,
    /// Where it starts in the text.
    at: usize,
    glyphs: GlyphRun,
}

/// A box around text whose end has not been reached.
struct OpenBox {
    border: Border,
    from: f32,
    top: f32,
    bottom: f32,
}

/// Turns atoms into display items, joining those that look alike.
struct Painter<'a> {
    shaped: &'a ShapedText,
    format: &'a LineFormat<'a>,
    line: &'a mut Line,
    level: Level,
    x: f32,
    run: Option<OpenRun>,
    framed: Option<OpenBox>,
}

impl Painter<'_> {
    /// The baseline of a piece with this ascent and height.
    fn baseline(&self, ascent: i32, height: i32) -> f32 {
        let Level {
            baseline,
            top,
            height: line,
        } = self.level;
        let free = line - height as f32;
        match self.format.align {
            LineAlign::Baseline => baseline,
            LineAlign::Top => top + ascent as f32,
            LineAlign::Center => top + free / 2.0 + ascent as f32,
            LineAlign::Bottom => top + free + ascent as f32,
        }
    }

    /// Opens, enlarges or closes the box around text for the next atom.
    fn update_box(&mut self, atom: &Atom) {
        let style = &self.shaped.styles[atom.style];
        if self.framed.as_ref().map(|framed| framed.border) != style.border {
            self.flush();
            self.close_box();
        }
        let Some(border) = style.border else {
            return;
        };
        let top = self.baseline(style.ascent, style.height) - style.ascent as f32;
        let bottom = top + style.height as f32;
        let cut_edge = match atom.kind {
            AtomKind::Edge { .. } => 0,
            _ => border.width.0 + border.space.0,
        };
        let framed = self.framed.get_or_insert(OpenBox {
            border,
            from: self.x - cut_edge as f32,
            top,
            bottom,
        });
        framed.top = framed.top.min(top);
        framed.bottom = framed.bottom.max(bottom);
    }

    fn close_box(&mut self) {
        let Some(framed) = self.framed.take() else {
            return;
        };
        let round = |value: f32| value.round() as i32;
        let (left, right) = (round(framed.from), round(self.x));
        let (top, bottom) = (round(framed.top), round(framed.bottom));
        let items = box_items([left, top, right, bottom], [Some(framed.border); 4]);
        self.line.items.extend(items);
    }

    fn atom(&mut self, atom: &Atom, tab: Option<SetTab>, stretch: f32, ends_line: bool) {
        self.update_box(atom);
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
                if let Some(OpenRun { glyphs: run, .. }) = &mut self.run {
                    run.text = SOFT_HYPHEN.to_string().into();
                }
                self.x += width;
                // In a line from right to left, other text follows.
                self.flush();
            }
            AtomKind::SoftHyphen(..) | AtomKind::AutoHyphen(..) | AtomKind::Break(_) => {}
            AtomKind::Tab(_) => {
                if let Some(tab) = tab {
                    self.tab(atom, tab);
                    self.x += tab.width;
                }
            }
            AtomKind::Edge { .. } => {
                self.flush();
                let from = self.x;
                self.x += atom.width;
                if let Some(color) = self.shaped.styles[atom.style].background {
                    let area = self.text_box(atom.style, from);
                    self.line.items.push(Item::Rect(area, color));
                }
            }
            AtomKind::Object(object) => {
                self.flush();
                let area = Area {
                    x: self.x,
                    y: self.baseline(object.height, object.height)
                        - (object.height + object.raise) as f32,
                    width: object.width as f32,
                    height: object.height as f32,
                };
                let items = object.items.iter().cloned().map(|mut item| {
                    item.translate(area.x, area.y);
                    item
                });
                self.line.items.extend(items);
                self.link(atom, area);
                self.x += area.width;
            }
            AtomKind::Piece(piece) => {
                self.flush();
                let baseline = self.baseline(piece.ascent, piece.ascent + piece.descent);
                let items = piece.items.iter().cloned().map(|mut item| {
                    item.translate(self.x, baseline);
                    item
                });
                let style = &self.shaped.styles[atom.style];
                let items = self.read(style, atom.text.start, items.collect());
                self.line.items.extend(items);
                let area = Area {
                    x: self.x,
                    y: baseline - piece.ascent as f32,
                    width: atom.width,
                    height: (piece.ascent + piece.descent) as f32,
                };
                self.link(atom, area);
                self.x += atom.width;
            }
        }
    }

    fn glyphs(&mut self, atom: &Atom, glyphs: Range<usize>, stretch: f32) {
        let style = &self.shaped.styles[atom.style];
        let is_bare =
            matches!(atom.kind, AtomKind::Space(_)) && style.underline.is_some_and(|u| u.words);
        let joins = |run: &OpenRun| {
            run.style == atom.style
                && run.glyphs.font == atom.font
                && run.glyphs.upright == atom.upright
                && run.is_bare == is_bare
        };
        if !self.run.as_ref().is_some_and(joins) {
            self.flush();
            let glyphs = GlyphRun {
                font: atom.font,
                size: style.size,
                color: self.color(atom.style),
                x: self.x,
                y: self.baseline(style.ascent, style.height) - style.raise,
                text: self.shaped.text.clone(),
                glyphs: Vec::new(),
                upright: atom.upright,
                stretch: style.stretch,
                mode: match style.outline {
                    true => TextMode::Hollow,
                    false => TextMode::Filled,
                },
            };
            self.run = Some(OpenRun {
                style: atom.style,
                is_bare,
                at: atom.text.start,
                glyphs,
            });
        }
        if let Some(OpenRun {
            glyphs: run, at, ..
        }) = &mut self.run
        {
            *at = atom.text.start.min(*at);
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
        if let Some(mut run) = self.run.take() {
            run.glyphs.glyphs.shrink_to_fit();
            let from = run.glyphs.x;
            self.decorate(run.style, from, Some(run.glyphs), run.is_bare, Some(run.at));
        }
    }

    /// The area of text with this style from `from` to the current position.
    fn text_box(&self, style: usize, from: f32) -> Area {
        let style = &self.shaped.styles[style];
        Area {
            x: from,
            y: self.baseline(style.ascent, style.height) - style.ascent as f32,
            width: self.x - from,
            height: style.height as f32,
        }
    }

    /// Names a piece of content that starts at a place in the text, if it is read.
    fn read(&self, style: &TextStyle, at: usize, items: Vec<Item>) -> Vec<Item> {
        if style.tag == 0 || items.is_empty() {
            return items;
        }
        let description = style.link.as_ref().map(|link| self.link_text(link));
        vec![Item::Tagged(Box::new(Tagged {
            id: ContentId(style.tag),
            at: at as u32,
            description,
            text: None,
            items,
        }))]
    }

    /// What a link of the paragraph says.
    fn link_text(&self, link: &Arc<LinkTarget>) -> Arc<str> {
        let is_own = |atom: &&Atom| {
            let own = self.shaped.styles[atom.style].link.as_ref();
            own.is_some_and(|own| own == link)
        };
        let atoms = self.shaped.atoms.iter().filter(is_own);
        let text: String = atoms
            .map(|atom| &self.shaped.text[atom.text.clone()])
            .collect();
        let is_shown = |c: char| c.is_alphanumeric() || c.is_ascii_graphic();
        let words = text
            .split_whitespace()
            .filter(|word| word.contains(is_shown));
        let words: Vec<_> = words.collect();
        match (words.is_empty(), &**link) {
            (false, _) => words.join(" ").into(),
            (true, LinkTarget::Uri(own) | LinkTarget::Bookmark(own)) => own.as_str().into(),
        }
    }

    /// Makes the area of an object a link.
    fn link(&mut self, atom: &Atom, area: Area) {
        let style = &self.shaped.styles[atom.style];
        if let Some(link) = &style.link {
            let link = vec![Item::Link(area, link.clone())];
            let link = self.read(style, atom.text.start, link);
            self.line.items.extend(link);
        }
    }

    /// Adds a blank that is only read, for one at the end of a line, a tab or a line break.
    fn blank(&mut self, atom: &Atom) {
        let style = &self.shaped.styles[atom.style];
        let glyph = match &atom.kind {
            AtomKind::Space(own) => self.shaped.glyphs.get(own.start),
            AtomKind::Tab(_) | AtomKind::Break(_) => self.shaped.leaders.get(&(atom.style, ' ')),
            _ => None,
        };
        let Some(glyph) = glyph.filter(|_| style.tag != 0) else {
            return;
        };
        let run = GlyphRun {
            font: atom.font,
            size: style.size,
            color: self.color(atom.style),
            x: self.x,
            y: self.baseline(style.ascent, style.height) - style.raise,
            text: " ".into(),
            glyphs: vec![Glyph {
                text: 0..1,
                ..glyph.clone()
            }],
            upright: false,
            stretch: style.stretch,
            mode: TextMode::Filled,
        };
        let items = self.read(style, atom.text.start, vec![Item::Text(run)]);
        self.line.items.extend(items);
    }

    /// `at` tells where the content is in the text. Without it, it only fills a tab.
    fn decorate(
        &mut self,
        index: usize,
        from: f32,
        content: Option<GlyphRun>,
        is_bare: bool,
        at: Option<usize>,
    ) {
        let style = &self.shaped.styles[index];
        let text_box = self.text_box(index, from);
        if let Some(background) = style.background {
            self.line.items.push(Item::Rect(text_box, background));
        }
        let color = self.color(index);
        let baseline = self.baseline(style.ascent, style.height) - style.raise;
        let mut text = Vec::new();
        if let (Some(marks), Some(run)) = (&style.emphasis, &content) {
            marks.draw(run, color, &mut text);
        }
        text.extend(content.map(Item::Text));
        if let Some(underline) = style.underline.filter(|_| !is_bare) {
            let color = underline.color.unwrap_or(color);
            let (line, at) = (style.lines[0], [from, baseline]);
            text.extend(underline_items(underline, line, at, text_box.width, color));
        }
        let strike = style.lines[1];
        let mut strike_out = |top: f32, height: f32| {
            let area = Area {
                x: from,
                y: baseline + top,
                width: text_box.width,
                height,
            };
            text.push(Item::Rect(area, color));
        };
        match style.strikes {
            0 => {}
            1 => strike_out(strike.top, strike.width),
            _ => {
                let thin = 2.0 * strike.width / 3.0;
                strike_out(strike.top - strike.width / 2.0, thin);
                strike_out(strike.top - strike.width / 2.0 + 3.0 * thin, thin);
            }
        }
        if style.shadow || style.relief != Relief::None {
            text = self.with_depth(index, text);
        }
        if style.opacity < 1.0 {
            text = vec![Item::Group(Group {
                transform: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                clip: None,
                opacity: style.opacity,
                items: text,
            })];
        }
        let link = style.link.as_ref();
        let link = link.map(|link| Item::Link(text_box, link.clone()));
        let items = match at {
            Some(at) => {
                text.extend(link);
                self.read(style, at, text)
            }
            None => {
                let link = self.read(style, 0, link.into_iter().collect());
                text.into_iter().chain(link).collect()
            }
        };
        self.line.items.extend(items);
    }

    /// Adds the shadow or relief of text behind it, as LibreOffice's
    /// `PDFWriterImpl::drawShadow` and `drawRelief` do.
    fn with_depth(&self, style: usize, text: Vec<Item>) -> Vec<Item> {
        const BLACK: Rgb = Rgb(0, 0, 0);
        const WHITE: Rgb = Rgb(255, 255, 255);
        const LIGHT_GREY: Rgb = Rgb(192, 192, 192);
        /// Distance of the two layers of a relief.
        const RELIEF: f32 = 6.0;
        let color = self.color(style);
        let style = &self.shaped.styles[style];
        let (behind, front, distance) = match style.relief {
            Relief::None => {
                let behind = if color == BLACK { LIGHT_GREY } else { BLACK };
                (behind, color, style.height as f32 / 40.0)
            }
            relief => {
                let front = if color == BLACK { WHITE } else { color };
                let behind = if front == WHITE { BLACK } else { LIGHT_GREY };
                let distance = match relief {
                    Relief::Engraved => -RELIEF,
                    _ => RELIEF,
                };
                (behind, front, distance)
            }
        };
        let paint = |item: &Item, to: Rgb| {
            let mut item = item.clone();
            match &mut item {
                Item::Text(run) => run.color = to,
                Item::Rect(_, color) => *color = to,
                _ => {}
            }
            item
        };
        let mut out: Vec<Item> = Vec::with_capacity(2 * text.len());
        out.extend(text.iter().map(|item| {
            let mut item = paint(item, behind);
            if let Item::Text(run) = &mut item {
                run.mode = TextMode::Decoration;
            }
            item.translate(distance, distance);
            item
        }));
        out.extend(text.iter().map(|item| paint(item, front)));
        out
    }

    fn tab(&mut self, atom: &Atom, tab: SetTab) {
        self.flush();
        let from = self.x;
        let color = self.color(atom.style);
        let style = &self.shaped.styles[atom.style];
        let (size, baseline) = (style.size, self.baseline(style.ascent, style.height));
        let leader = tab.leader.and_then(|c| {
            let glyph = self.shaped.leaders.get(&(atom.style, c))?;
            let width = glyph.advance * size;
            // Underscores must join up, so one more is drawn.
            let count = (tab.width / width).floor() as usize + usize::from(c == '_');
            let glyphs = (0..count).map(|i| Glyph {
                text: i * c.len_utf8()..(i + 1) * c.len_utf8(),
                ..glyph.clone()
            });
            (width >= 1.0).then(|| GlyphRun {
                font: atom.font,
                size,
                color,
                x: from,
                y: baseline,
                text: c.to_string().repeat(count).into(),
                glyphs: glyphs.collect(),
                upright: false,
                stretch: style.stretch,
                mode: TextMode::Filled,
            })
        });
        self.x += tab.width;
        let is_bare = style.underline.is_some_and(|underline| underline.words);
        self.decorate(atom.style, from, leader, is_bare, None);
        self.x = from;
        self.blank(atom);
    }
}
