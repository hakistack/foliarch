//! Page formats of text documents, with their headers and footers.

use std::sync::Arc;

use foliarch_core::drawing::{Fill, Paint};
use foliarch_core::word::{
    Alignment, BaseLines, Block, Border, HeaderFooter, MarginBox, MarginRoom, NoteLine,
    PageBorders, PageFill, PageGeometry, ParagraphSpace, Rgb, Section, TextDirection,
};
use foliarch_core::{Result, Twips};
use roxmltree::Node;

use crate::body::{Out, Reader, columns_of, text_width};
use crate::document::PageFills;
use crate::graphic::Look;
use crate::list::format;
use crate::object::FILL;
use crate::paragraph::sides;
use crate::style::Chain;
use crate::xml::{child, color, get, is_true, length, percent};

/// Longest side of a page in twips, 3 m as in LibreOffice.
const MAX_LENGTH: i32 = 170_079;
/// Margins where the document gives none.
const MARGIN: Twips = Twips(1134);
const USUAL: &str = "Standard";

impl<'a, 'd: 'a, 'x: 'd> Reader<'a, '_, 'd, 'x> {
    /// A section without content in the format of a master page, or of the usual
    /// one.
    pub fn page_format(&mut self, name: Option<&'d str>) -> Result<Section> {
        if let Some((known, rtl)) = self.page_formats.get(&name) {
            self.page_rtl = *rtl;
            return Ok(known.clone());
        }
        let own = self.read_format(name)?;
        self.page_formats.insert(name, (own.clone(), self.page_rtl));
        Ok(own)
    }

    fn read_format(&mut self, name: Option<&'d str>) -> Result<Section> {
        let Some(master) = self.master(name) else {
            return Ok(Section {
                page: PageGeometry {
                    width: Twips(11906),
                    height: Twips(16838),
                    top: MARGIN,
                    bottom: MARGIN,
                    left: MARGIN,
                    right: MARGIN,
                    header: MARGIN,
                    footer: MARGIN,
                    gutter: Twips::ZERO,
                },
                ..Default::default()
            });
        };
        let own = get(master, "style:name");
        let next = |n| {
            let next = get(n, "style:next-style-name").filter(|next| !next.is_empty());
            next.filter(|next| Some(*next) != get(n, "style:name"))
        };
        let mut out = self.format(master)?;
        if let Some(next_name) = next(master)
            && let Some(following) = self.master(Some(next_name))
            && get(following, "style:name") != own
        {
            if next(following).is_some() {
                let message = "only the first two formats of a sequence of pages are used";
                self.approximated("odt.page-sequence", message);
            }
            let rtl = self.page_rtl;
            out.following = Some(Box::new(self.format(following)?));
            self.page_rtl = rtl;
        }
        Ok(out)
    }

    fn master(&self, name: Option<&str>) -> Option<Node<'d, 'x>> {
        let all = &self.all_styles[1].masters;
        let named = |name: &str| {
            let mut all = all.iter().copied();
            all.find(|n| get(*n, "style:name") == Some(name))
        };
        name.and_then(named)
            .or_else(|| named(USUAL))
            .or_else(|| all.first().copied())
    }

    fn format(&mut self, master: Node<'d, 'x>) -> Result<Section> {
        let layouts = &self.all_styles[1].layouts;
        let layout = get(master, "style:page-layout-name").and_then(|name| layouts.get(name));
        let layout = layout.copied();
        let own = layout.and_then(|n| child(n, "style:page-layout-properties"));
        let property = |name: &str| own.and_then(|n| get(n, name));
        let mut out = Section::default();
        let size = |name: &str, usual: i32| {
            let size = property(name).and_then(length).filter(|size| size.0 > 0);
            Twips(size.map_or(usual, |size| size.0.min(MAX_LENGTH)))
        };
        let mut borders = [None; 4];
        let mut padding = [Twips::ZERO; 4];
        if let Some(own) = own {
            sides(own, &mut borders, &mut padding);
        }
        let margin = |name: &str| {
            let side = property(name).or_else(|| property("fo:margin"));
            Twips(
                side.and_then(length)
                    .unwrap_or(MARGIN)
                    .0
                    .clamp(0, MAX_LENGTH),
            )
        };
        let margins = [
            margin("fo:margin-top"),
            margin("fo:margin-right"),
            margin("fo:margin-bottom"),
            margin("fo:margin-left"),
        ];
        let edge = |i: usize| {
            let border: Option<Border> = borders[i];
            padding[i] + border.map_or(Twips::ZERO, |border| border.width)
        };
        let [top, right, bottom, left] = std::array::from_fn(|i| margins[i] + edge(i));
        out.page = PageGeometry {
            width: size("fo:page-width", 11906),
            height: size("fo:page-height", 16838),
            top,
            bottom,
            left,
            right,
            header: top,
            footer: bottom,
            gutter: Twips::ZERO,
        };
        // `loext:margin-gutter` is part of the margins already.
        if out.page.width.0 - (left + right).0 < 20 {
            (out.page.left, out.page.right) = (Twips::ZERO, Twips::ZERO);
        }
        // Their distance counts from the edge of the page.
        let line = |i: usize| {
            borders[i].map(|border| Border {
                space: margins[i],
                ..border
            })
        };
        let edges = &mut out.borders.edges;
        [edges.top, edges.end, edges.bottom, edges.start] = std::array::from_fn(line);
        out.borders = PageBorders {
            from_page: true,
            ..std::mem::take(&mut out.borders)
        };
        let line = own.and_then(|n| child(n, "style:footnote-sep"));
        out.note_line = Some(line.map_or(NOTE_LINE, note_line));
        if let Some(name) = property("style:register-truth-ref-style-name") {
            let look = self.look(Some(name));
            out.base_lines = Some(BaseLines {
                run: look.run.clone(),
                spacing: look.props.line_height.spacing(),
            });
        }
        if let Some(format_name) = property("style:num-format") {
            out.page_number_format = format(format_name);
        }
        let usage = layout.and_then(|n| get(n, "style:page-usage"));
        self.mirrors_margins |= usage == Some("mirrored");
        if matches!(property("style:layout-grid-mode"), Some("line" | "both")) {
            let part = |name| property(name).and_then(length).unwrap_or_default();
            let pitch = part("style:layout-grid-base-height");
            let pitch = pitch + part("style:layout-grid-ruby-height");
            out.grid_pitch = Some(pitch).filter(|pitch| pitch.0 > 20);
        }
        out.direction = match property("style:writing-mode") {
            Some("tb-rl") => TextDirection::Upright,
            Some("tb-lr") => TextDirection::UprightFromLeft,
            _ => TextDirection::Horizontal,
        };
        self.page_rtl = property("style:writing-mode") == Some("rl-tb");
        out.line_numbers = self.line_numbers;
        out.background = self.page_background(master, own, margins)?;

        let available = std::mem::replace(&mut self.available, text_width(&out));
        self.margins(master, layout, &mut out)?;
        self.available = available;
        if let Some(n) = own.and_then(|n| child(n, "style:columns")) {
            (out.columns, out.column_line) = columns_of(n, text_width(&out));
            out.fills_columns = true;
        }
        Ok(out)
    }

    /// Reads what a page is painted with. `room` is the space between its edges
    /// and its border.
    fn page_background(
        &mut self,
        master: Node<'d, 'x>,
        own: Option<Node<'d, 'x>>,
        room: [Twips; 4],
    ) -> Result<Option<PageFill>> {
        const DRAWN: &str = "style:drawing-page-properties";
        let Some(own) = own else {
            return Ok(None);
        };
        // `PageStyleContext`: the style for drawing pages wins.
        let drawn = self.all_styles[1].chain("drawing-page", get(master, "draw:style-name"));
        let drawn = drawn
            .properties(DRAWN)
            .find(|n| get(*n, "draw:fill").is_some());
        let (from, kind) = match drawn {
            Some(drawn) => (drawn, DRAWN),
            None => (own, "style:page-layout-properties"),
        };
        let fill = self.area_fill(from, kind)?;
        let is_picture = fill.as_ref().is_some_and(|fill| {
            let picture = child(from, "style:background-image").unwrap_or(from);
            let repeats = get(picture, "style:repeat").unwrap_or("repeat") == "repeat";
            matches!(fill.paint, Paint::Picture(..)) && !repeats
        });
        let is_whole = match get(from, "draw:background-size") {
            Some(size) => size == "full",
            None => match self.rules.page_fills {
                PageFills::Whole => true,
                PageFills::PicturesInside => !is_picture,
                PageFills::Inside => false,
            },
        };
        Ok(fill.map(|fill| PageFill {
            fill,
            insets: if is_whole { [Twips::ZERO; 4] } else { room },
        }))
    }

    /// Reads what an area with these properties is painted with.
    pub fn area_fill(&mut self, own: Node<'d, 'x>, kind: &'static str) -> Result<Option<Fill>> {
        let look = Look {
            styles: self.styles,
            chain: own.parent().map(|n| Chain::of(vec![n])).unwrap_or_default(),
            kind,
            base: "",
        };
        if look.get("draw:fill").is_some() {
            return look.fill(FILL, &mut self.files, self.diagnostics);
        }
        let usual = get(own, "fo:background-color")
            .and_then(color)
            .map(Fill::from);
        let picture = child(own, "style:background-image").filter(|n| {
            get(*n, "xlink:href").is_some() || child(*n, "office:binary-data").is_some()
        });
        let Some(n) = picture else {
            return Ok(usual);
        };
        let repeat = get(n, "style:repeat").unwrap_or("repeat");
        let place = get(n, "style:position").unwrap_or("center");
        let paint = look.picture(n, repeat, place, &mut self.files, self.diagnostics)?;
        let fill = paint.map(|paint| Fill {
            paint,
            ..Fill::from(FILL)
        });
        Ok(fill.or(usual))
    }

    /// Reads the headers and footers of a master page.
    fn margins(
        &mut self,
        master: Node<'d, 'x>,
        layout: Option<Node<'d, 'x>>,
        out: &mut Section,
    ) -> Result<()> {
        let mut has_first = false;
        let mut has_even = false;
        for is_header in [true, false] {
            let (kind, names, near) = match is_header {
                true => (
                    "style:header-style",
                    ["style:header", "style:header-left", "style:header-first"],
                    "fo:margin-bottom",
                ),
                false => (
                    "style:footer-style",
                    ["style:footer", "style:footer-left", "style:footer-first"],
                    "fo:margin-top",
                ),
            };
            let is_shown = |n: &Node| get(*n, "style:display") != Some("false");
            let Some(usual) = child(master, names[0]).filter(is_shown) else {
                continue;
            };
            let own = layout.and_then(|n| child(n, kind));
            let own = own.and_then(|n| child(n, "style:header-footer-properties"));
            let size = |name: &str| own.and_then(|n| get(n, name)).and_then(length);
            let limited = |size: Twips| Twips(size.0.clamp(0, MAX_LENGTH));
            let gap = limited(size(near).unwrap_or_default());
            let fixed = size("svg:height");
            let height = limited(fixed.or_else(|| size("fo:min-height")).unwrap_or_default());
            let height = height.max(gap);
            let is_dynamic = own.is_some_and(|n| is_true(get(n, "style:dynamic-spacing")));
            let own_gap = if is_dynamic { Twips::ZERO } else { gap };
            let MarginRoom {
                header_gap,
                footer_gap,
                footer_height,
            } = &mut out.margin_room;
            let side = match is_header {
                true => {
                    *header_gap = own_gap;
                    &mut out.page.top
                }
                false => {
                    *footer_gap = own_gap;
                    *footer_height = height - gap;
                    &mut out.page.bottom
                }
            };
            *side += height;
            if fixed.is_some() {
                // The text does not make room for more than that.
                *side = -*side;
            }
            if let Some(own) = own {
                let mut borders = [None; 4];
                let mut padding = [Twips::ZERO; 4];
                sides(own, &mut borders, &mut padding);
                let [above, right, below, left] = borders;
                let [top, end, bottom, start] = padding;
                out.margin_boxes[usize::from(!is_header)] = MarginBox {
                    fill: self.area_fill(own, "style:header-footer-properties")?,
                    borders: [left, above, right, below],
                    padding: [start, top, end, bottom],
                };
            }
            let content = self.margin(usual)?;
            let even = child(master, names[1]).filter(is_shown);
            let first = child(master, names[2]);
            let first = first
                .or_else(|| child(master, loext(names[2])))
                .filter(is_shown);
            let mut read = |n: Option<Node<'d, 'x>>| match n {
                Some(n) => self.margin(n).map(Some),
                None => Ok(Some(content.clone())),
            };
            let all = HeaderFooter {
                even: read(even)?,
                first: read(first)?,
                default: Some(content.clone()),
            };
            has_first |= first.is_some();
            has_even |= even.is_some();
            match is_header {
                true => out.headers = all,
                false => out.footers = all,
            }
        }
        out.title_page = has_first;
        self.has_even_headers |= has_even;
        Ok(())
    }

    fn margin(&mut self, n: Node<'d, 'x>) -> Result<Arc<Vec<Block>>> {
        let body = std::mem::replace(&mut self.styles, self.all_styles[1]);
        let waiting = std::mem::take(&mut self.waiting);
        let mut out = Out::default();
        self.blocks(n.children(), None, &mut out)?;
        self.styles = body;
        if !self.waiting.is_empty() {
            self.dropped("odt.anchor", "an object without a paragraph was dropped");
        }
        self.waiting = waiting;
        if let Some(Block::Paragraph(last)) = out.blocks.last_mut()
            && !self.rules.space_in_headers
        {
            last.props.space_after = Some(ParagraphSpace::Fixed(Twips::ZERO));
        }
        Ok(Arc::new(out.blocks))
    }
}

/// The name that LibreOffice gives an element before the standard has it.
fn loext(name: &'static str) -> &'static str {
    match name {
        "style:header-first" => "loext:header-first",
        _ => "loext:footer-first",
    }
}

/// The line above footnotes where a document gives none.
const NOTE_LINE: NoteLine = NoteLine {
    before: Twips(57),
    after: Twips(57),
    width: Twips(10),
    length: 25,
    align: Alignment::Start,
    color: Rgb(0, 0, 0),
};

fn note_line(n: Node) -> NoteLine {
    let side = |name| get(n, name).and_then(length).unwrap_or_default();
    let share = get(n, "style:rel-width").and_then(percent).unwrap_or(0.0);
    let is_drawn = get(n, "style:line-style") != Some("none");
    NoteLine {
        before: side("style:distance-before-sep"),
        after: side("style:distance-after-sep"),
        width: if is_drawn {
            side("style:width")
        } else {
            Twips::ZERO
        },
        length: (share * 100.0).clamp(0.0, 100.0) as u8,
        align: match get(n, "style:adjustment") {
            Some("center") => Alignment::Center,
            Some("right") => Alignment::End,
            _ => Alignment::Start,
        },
        color: get(n, "style:color")
            .and_then(color)
            .unwrap_or(Rgb(0, 0, 0)),
    }
}
