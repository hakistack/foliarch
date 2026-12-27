//! How form controls look.
//!
//! That is not part of any file of Excel, so that they are drawn in a plain
//! style.

use crate::Twips;
use crate::drawing::{Fill, PathCommand, Shape, ShapeOutline, Stroke, TextBox, TextFit};
use crate::word::{Block, CellAlign, Inline, Paragraph, Rgb, Run, RunProps, TextDirection};

const PIXEL: f32 = 15.0;
/// Size of the box or circle before a text.
const MARK: f32 = 11.0 * PIXEL;
/// Space beside such marks, and between a frame and its text.
const SPACE: f32 = 3.0 * PIXEL;
/// Width of the buttons of lists.
const BUTTON: f32 = 16.0 * PIXEL;

const BLACK: Rgb = Rgb(0, 0, 0);
const WHITE: Rgb = Rgb(255, 255, 255);
const FRAME: Rgb = Rgb(0x7A, 0x7A, 0x7A);
const FACE: Rgb = Rgb(0xF0, 0xF0, 0xF0);

/// Kinds of form controls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlKind {
    /// A box that can be ticked.
    CheckBox,
    /// A circle of which one in a group is chosen.
    Radio,
    /// A button.
    Button,
    /// A frame with a title around other controls.
    GroupBox,
    /// Text.
    Label,
    /// Text that can be changed.
    Edit,
    /// The chosen entry of a list that opens.
    DropDown,
    /// A list.
    List,
    /// Two buttons that change a number.
    Spinner,
    /// A bar that stands for a number.
    ScrollBar,
}

/// A form control.
#[derive(Clone, Debug)]
pub struct Control {
    /// What it is.
    pub kind: ControlKind,
    /// Width and height.
    pub size: [Twips; 2],
    /// Its text.
    pub text: Vec<Paragraph>,
    /// Where the text is.
    pub align: CellAlign,
    /// Whether it is chosen: 0 for no, 1 for yes, 2 for neither.
    pub state: usize,
    /// The number of a bar or the first visible entry of a list, and the lowest
    /// and the highest number.
    pub range: [usize; 3],
    /// Entries of a list.
    pub items: Vec<String>,
    /// Number of the chosen entry, counted from 1.
    pub chosen: usize,
}

impl Control {
    /// Draws the control.
    pub fn draw(self) -> Shape {
        let [width, height] = self.lengths();
        let (kind, align) = (self.kind, self.align);
        let all = [0.0, 0.0, width, height];
        let frame = |fill| self.path(&rectangle(all), Some(fill), Some(FRAME));
        let button = [width - BUTTON, 0.0, BUTTON.min(width), height];
        match kind {
            ControlKind::CheckBox | ControlKind::Radio => {
                let top = match align {
                    CellAlign::Top => SPACE,
                    CellAlign::Center => (height - MARK) / 2.0,
                    CellAlign::Bottom => height - MARK - SPACE,
                };
                let mark = self.mark(kind == ControlKind::Radio, [SPACE, top]);
                let left = MARK + 3.0 * SPACE;
                let text = self.text_box(self.text.clone(), [left, 0.0, 0.0, 0.0], align);
                shape(mark, text)
            }
            ControlKind::Button => {
                let text = self.text_box(self.text.clone(), [SPACE; 4], align);
                shape(vec![frame(FACE)], text)
            }
            ControlKind::GroupBox => {
                let title = self.text_box(
                    self.text.clone(),
                    [3.0 * SPACE, 0.0, SPACE, 0.0],
                    CellAlign::Top,
                );
                shape(vec![self.group_line()], title)
            }
            ControlKind::Label => shape(
                Vec::new(),
                self.text_box(self.text.clone(), [0.0; 4], align),
            ),
            ControlKind::Edit => {
                let text = self.text_box(self.text.clone(), [SPACE; 4], align);
                shape(vec![frame(WHITE)], text)
            }
            ControlKind::DropDown => {
                let chosen = self.chosen.checked_sub(1);
                let chosen = chosen.and_then(|i| self.items.get(i));
                let lines = chosen.map(|line| plain(line)).into_iter().collect();
                let insets = [SPACE, 0.0, BUTTON, 0.0];
                let arrow = [button[0] + BUTTON / 4.0, height / 2.0, BUTTON / 2.0];
                shape(
                    vec![
                        frame(WHITE),
                        self.path(&rectangle(button), Some(FACE), Some(FRAME)),
                        self.path(&triangle(arrow, false), Some(BLACK), None),
                    ],
                    self.text_box(lines, insets, CellAlign::Center),
                )
            }
            ControlKind::List => {
                let first = self.range[0];
                // About as many lines as there is room for.
                let room = (height / 240.0) as usize;
                let items = self.items.iter().skip(first).take(room);
                let lines = items.map(|line| plain(line)).collect();
                let text = self.text_box(lines, [SPACE, SPACE / 3.0, 0.0, 0.0], CellAlign::Top);
                shape(vec![frame(WHITE)], text)
            }
            ControlKind::Spinner | ControlKind::ScrollBar => {
                shape(self.scroll_bar(kind == ControlKind::ScrollBar), None)
            }
        }
    }

    fn lengths(&self) -> [f32; 2] {
        self.size.map(|side| side.0 as f32)
    }

    /// A path in twips, scaled to the size of the control.
    fn path(&self, path: &[PathCommand], fill: Option<Rgb>, line: Option<Rgb>) -> ShapeOutline {
        let [width, height] = self.lengths();
        let scaled = |[x, y]: [f32; 2]| [x / width, y / height];
        let steps = path.iter().map(|step| match *step {
            PathCommand::Move(at) => PathCommand::Move(scaled(at)),
            PathCommand::Line(at) => PathCommand::Line(scaled(at)),
            PathCommand::Curve(a, b, at) => PathCommand::Curve(scaled(a), scaled(b), scaled(at)),
            PathCommand::Close => PathCommand::Close,
        });
        ShapeOutline {
            path: steps.collect(),
            fill: fill.map(Fill::from),
            stroke: line.map(|color| Stroke::solid(color, PIXEL)),
            ends: [None; 2],
        }
    }

    fn text_box(
        &self,
        paragraphs: Vec<Paragraph>,
        insets: [f32; 4],
        align: CellAlign,
    ) -> Option<TextBox> {
        let blocks: Vec<_> = paragraphs.into_iter().map(Block::Paragraph).collect();
        (!blocks.is_empty()).then(|| TextBox {
            blocks: blocks.into(),
            before: Vec::new(),
            continues: false,
            area: [0.0, 0.0, 1.0, 1.0],
            insets: insets.map(|inset| Twips(inset as i32)),
            direction: TextDirection::Horizontal,
            stays_upright: false,
            rotation: 0.0,
            clips: false,
            align,
            place: None,
            columns: None,
            fit: TextFit::Spill,
            color: Some(BLACK),
            warp: None,
        })
    }

    /// The box or circle of a choice.
    fn mark(&self, is_radio: bool, [x, y]: [f32; 2]) -> Vec<ShapeOutline> {
        let own = [x, y, MARK, MARK];
        let state = self.state;
        let at = |across: f32, down: f32| [x + MARK * across, y + MARK * down];
        if is_radio {
            let mut out = vec![self.path(&ellipse(own), Some(WHITE), Some(BLACK))];
            if state > 0 {
                let dot = [x + MARK * 0.25, y + MARK * 0.25, MARK * 0.5, MARK * 0.5];
                out.push(self.path(&ellipse(dot), Some(BLACK), None));
            }
            return out;
        }
        // Neither on nor off.
        let fill = if state == 2 { FRAME } else { WHITE };
        let mut out = vec![self.path(&rectangle(own), Some(fill), Some(BLACK))];
        if state == 1 {
            let tick = [
                PathCommand::Move(at(0.2, 0.5)),
                PathCommand::Line(at(0.42, 0.74)),
                PathCommand::Line(at(0.82, 0.26)),
            ];
            let mut tick = self.path(&tick, None, Some(BLACK));
            tick.stroke = Some(Stroke::solid(BLACK, 1.5 * PIXEL));
            out.push(tick);
        }
        out
    }

    /// The line around a group, with a gap for its title.
    fn group_line(&self) -> ShapeOutline {
        let [width, height] = self.lengths();
        let runs = self.text.iter().take(1).flat_map(|line| &line.runs);
        let (mut size, mut title) = (160, 0.0);
        for run in runs {
            size = run.props.size.unwrap_or(Twips(size)).0;
            for part in &run.content {
                if let Inline::Text(text) = part {
                    // About the width of a letter.
                    title += text.chars().count() as f32 * size as f32 * 0.5;
                }
            }
        }
        let top = size as f32 * 0.6;
        let mut path = Vec::new();
        if title > 0.0 {
            let start = 2.5 * SPACE;
            let end = (start + title + SPACE).min(width);
            path.push(PathCommand::Move([end, top]));
            path.push(PathCommand::Line([width, top]));
            path.push(PathCommand::Line([width, height]));
            path.push(PathCommand::Line([0.0, height]));
            path.push(PathCommand::Line([0.0, top]));
            path.push(PathCommand::Line([start, top]));
        } else {
            path = rectangle([0.0, top, width, height - top]);
        }
        self.path(&path, None, Some(FRAME))
    }

    /// Two buttons with arrows, and between them the place of the value.
    fn scroll_bar(&self, has_track: bool) -> Vec<ShapeOutline> {
        let [width, height] = self.lengths();
        let across = has_track && width > height;
        let (length, depth) = if across {
            (width, height)
        } else {
            (height, width)
        };
        let end = match has_track {
            true => (18.0 * PIXEL).min(length / 2.0),
            false => length / 2.0,
        };
        // Along the bar and across it.
        let turned = |[x, y, width, height]: [f32; 4]| match across {
            true => [x, y, width, height],
            false => [y, x, height, width],
        };
        let mut out = Vec::new();
        if has_track {
            out.push(self.path(
                &rectangle([0.0, 0.0, width, height]),
                Some(FACE),
                Some(FRAME),
            ));
            let [low, high] = [self.range[1], self.range[2]].map(|v| v as f32);
            let part = (self.range[0] as f32 - low) / (high - low).max(1.0);
            let room = (length - 3.0 * end).max(0.0);
            let thumb = [end + room * part.clamp(0.0, 1.0), 0.0, end.min(room), depth];
            out.push(self.path(&rectangle(turned(thumb)), Some(WHITE), Some(FRAME)));
        }
        for (start, is_first) in [(0.0, true), (length - end, false)] {
            let own = turned([start, 0.0, end, depth]);
            out.push(self.path(&rectangle(own), Some(FACE), Some(FRAME)));
            let size = own[2].min(own[3]) / 2.0;
            let [x, y] = [own[0] + own[2] / 2.0, own[1] + own[3] / 2.0];
            let arrow = triangle([x - size / 2.0, y, size], is_first);
            // The arrow points up or down; those to the sides swap directions.
            let arrow: Vec<_> = arrow
                .into_iter()
                .map(|step| {
                    let turn = |at: [f32; 2]| match across {
                        true => [x + at[1] - y, y + at[0] - x],
                        false => at,
                    };
                    match step {
                        PathCommand::Move(at) => PathCommand::Move(turn(at)),
                        PathCommand::Line(at) => PathCommand::Line(turn(at)),
                        other => other,
                    }
                })
                .collect();
            out.push(self.path(&arrow, Some(BLACK), None));
        }
        out
    }
}

fn shape(outlines: Vec<ShapeOutline>, text: Option<TextBox>) -> Shape {
    Shape {
        outlines,
        text,
        halos: Vec::new(),
    }
}

/// A line of a list, in the font that Windows uses there.
fn plain(text: &str) -> Paragraph {
    let font = Some("Segoe UI".to_owned());
    Paragraph {
        runs: vec![Run {
            props: RunProps {
                font: font.clone(),
                font_east_asia: font.clone(),
                font_complex: font,
                size: Some(Twips(160)),
                ..Default::default()
            }
            .into(),
            content: vec![Inline::Text(text.to_owned())],
            ..Default::default()
        }],
        ..Default::default()
    }
}

fn rectangle([x, y, width, height]: [f32; 4]) -> Vec<PathCommand> {
    vec![
        PathCommand::Move([x, y]),
        PathCommand::Line([x + width, y]),
        PathCommand::Line([x + width, y + height]),
        PathCommand::Line([x, y + height]),
        PathCommand::Close,
    ]
}

fn ellipse([x, y, width, height]: [f32; 4]) -> Vec<PathCommand> {
    // Distance of control points that comes closest to a circle.
    const HANDLE: f32 = 0.5523;
    let at = |across: f32, down: f32| {
        [
            x + width * (across + 1.0) / 2.0,
            y + height * (down + 1.0) / 2.0,
        ]
    };
    let curve = |[a, b]: [f32; 2], [c, d]: [f32; 2]| {
        PathCommand::Curve(
            at(a + c * HANDLE, b + d * HANDLE),
            at(c + a * HANDLE, d + b * HANDLE),
            at(c, d),
        )
    };
    let sides = [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]];
    let mut out = vec![PathCommand::Move(at(1.0, 0.0))];
    out.extend((0..4).map(|i| curve(sides[i], sides[(i + 1) % 4])));
    out.push(PathCommand::Close);
    out
}

/// An arrow that points up or down, given its left end, middle and width.
fn triangle([x, y, size]: [f32; 3], up: bool) -> Vec<PathCommand> {
    let tip = if up { -size / 4.0 } else { size / 4.0 };
    vec![
        PathCommand::Move([x, y - tip]),
        PathCommand::Line([x + size, y - tip]),
        PathCommand::Line([x + size / 2.0, y + tip]),
        PathCommand::Close,
    ]
}
