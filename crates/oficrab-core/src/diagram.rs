//! Diagrams of SmartArt whose shapes have no size yet. A file describes how to
//! arrange them: algorithms place the parts, and constraints relate their
//! sizes (ECMA-376 Part 1, 21.4).

use crate::Twips;
use crate::drawing::Shape;
use crate::word::{Block, TextDirection};

/// A diagram.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Diagram {
    /// Its parts. The first is the whole diagram, and parents come before their
    /// children.
    pub nodes: Vec<DiagramNode>,
}

/// A part of a [`Diagram`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DiagramNode {
    /// Index of the part that holds it. That of the first is its own.
    pub parent: usize,
    /// Indexes of the parts in it.
    pub children: Vec<usize>,
    /// Name by which connectors refer to it.
    pub name: String,
    /// Whether it stands for the way between two others.
    pub is_transition: bool,
    /// How its children are placed.
    pub algorithm: Algorithm,
    /// Sizes and distances, of the part and of those in it, in order.
    pub constraints: Vec<Constraint>,
    /// What gives way when the content does not fit.
    pub rules: Vec<Rule>,
    /// What is drawn.
    pub shape: Option<DiagramShape>,
    /// Text.
    pub text: Option<DiagramText>,
    /// Whether the first children are drawn over the later ones.
    pub first_on_top: bool,
    /// Width and height that the user gave it, compared with those it has.
    pub scale: [f32; 2],
    /// How far the user moved it, in parts of its width and height.
    pub shift: [f32; 2],
    /// The same in parts of the size of the next part, where one follows it in
    /// that direction, and else of its own.
    pub neighbor_shift: [f32; 2],
    /// Index of the part that it follows when the user moves that.
    pub leader: Option<usize>,
}

/// The form of a part of a diagram.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DiagramShape {
    /// Name of the preset; `None` for a connector with the usual form.
    pub preset: Option<String>,
    /// Values of the preset's guides.
    pub adjustments: Vec<(String, String)>,
    /// Turn in degrees, clockwise.
    pub rotation: f32,
    /// Whether it is mirrored from left to right and from top to bottom.
    pub mirror: [bool; 2],
    /// How many shapes it moves up in the stack.
    pub order: i32,
    /// Whether only its text is visible.
    pub hidden: bool,
    /// Fill, line and effects, which its only outline has.
    pub paint: Shape,
}

impl DiagramShape {
    /// The values of the guides as [`crate::geometry::preset`] takes them.
    pub fn guides(&self) -> Vec<(&str, &str)> {
        let guides = self.adjustments.iter();
        guides
            .map(|(name, formula)| (&**name, &**formula))
            .collect()
    }
}

/// The text of a part of a diagram.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DiagramText {
    /// Paragraphs whose sizes are those of a text of [`NOMINAL_SIZE`] points,
    /// unless they are fixed.
    pub blocks: Vec<Block>,
    /// Which size each of them gets.
    pub levels: Vec<TextLevel>,
    /// Vertical position, from 0 for the top to 1 for the bottom.
    pub anchor: f32,
    /// Whether the lines together are in the middle.
    pub centered: bool,
    /// How the text turns with the shape.
    pub turn: TextTurn,
    /// How the lines run.
    pub direction: TextDirection,
    /// Space around it that the user set: left, top, right, bottom.
    pub insets: [Option<Twips>; 4],
}

/// Font size of the paragraphs in a [`DiagramText`], in points.
pub const NOMINAL_SIZE: i32 = 10;

/// Which size the text of a diagram gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextLevel {
    /// That of titles.
    Primary,
    /// That of list items, this deep in the list.
    Secondary(u8),
    /// Its own.
    Fixed,
}

/// How text turns with its shape.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextTurn {
    /// It stays horizontal.
    #[default]
    Upright,
    /// Like the shape, but never upside down.
    Readable,
    /// Like the shape.
    Whole,
}

/// How the children of a part of a diagram are placed.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Algorithm {
    /// There are none.
    #[default]
    Space,
    /// Where the constraints say.
    Composite {
        /// Width of the box divided by its height, if it is fixed.
        ratio: Option<f32>,
        /// Whether all together are in the middle, across and down.
        centered: [bool; 2],
    },
    /// In a row.
    Linear {
        /// From where to where.
        direction: Direction,
        /// Position of the row from 0 for left and top to 1 for right and
        /// bottom.
        align: [f32; 2],
        /// Position of each child across the row.
        node_align: [f32; 2],
    },
    /// In rows below each other.
    Snake {
        /// Whether the rows are columns.
        columns: bool,
        /// Whether they start at the right, and at the bottom.
        from_end: [bool; 2],
        /// Whether every second row runs back.
        turns_back: bool,
        /// Whether a shorter row is in the middle.
        centered: bool,
        /// Number of children in a row, if it is fixed.
        per_row: Option<usize>,
    },
    /// Around a circle.
    Cycle {
        /// Angle of the first child in degrees, clockwise from the top.
        start: f32,
        /// Angle that the children share.
        span: f32,
        /// Whether the children turn with it.
        turns: bool,
        /// Whether the first child is in the middle.
        has_center: bool,
    },
    /// An arrow or a line between other parts.
    Connector(Connector),
    /// The top of a branch and the parts below it.
    Root {
        /// Side of the root where the parts below it are.
        below: Direction,
        /// Position of the root along that side: 0 and 1 for its ends.
        align: f32,
    },
    /// Branches beside or below each other.
    Branches {
        /// From where to where.
        direction: Direction,
        /// Position of each branch across that: 0 and 1 for the ends.
        align: f32,
        /// Direction in which the second of two branches follows, where they
        /// stand in pairs.
        pairs: bool,
    },
    /// Steps of a triangle.
    Pyramid {
        /// Whether the widest step is at the top.
        upside_down: bool,
        /// Name of the shape in each child that is the step.
        step: String,
    },
}

/// Direction in which things follow each other.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Direction {
    /// To the right.
    #[default]
    Right,
    /// To the left.
    Left,
    /// Downwards.
    Down,
    /// Upwards.
    Up,
}

impl Direction {
    /// 0 if it is horizontal and 1 if it is vertical.
    pub fn axis(self) -> usize {
        usize::from(matches!(self, Self::Down | Self::Up))
    }

    /// Whether it is to the left or upwards.
    pub fn is_reversed(self) -> bool {
        matches!(self, Self::Left | Self::Up)
    }
}

/// How two parts are connected.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Connector {
    /// Names of the parts inside its neighbours where it starts and ends.
    pub ends: [Option<String>; 2],
    /// Points on them; the nearest of several.
    pub points: [Vec<ConnectorPoint>; 2],
    /// Form.
    pub route: Route,
    /// Whether it is a line and not an arrow with an area.
    pub is_line: bool,
    /// Whether there are arrowheads at the start and at the end.
    pub arrows: [bool; 2],
    /// Whether a line bends near its end, not near its start.
    pub bends_late: bool,
}

/// A point where a connector may start or end, from 0 for left and top to 1
/// for right and bottom; `None` where the way to the other middle crosses the
/// edge.
pub type ConnectorPoint = Option<[f32; 2]>;

/// Form of a [`Connector`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Route {
    /// Straight.
    #[default]
    Straight,
    /// With right angles.
    Bent,
    /// As a part of the circle on which the parts are.
    Curved,
}

/// A relation between sizes.
#[derive(Clone, Debug, PartialEq)]
pub struct Constraint {
    /// The parts that have the size.
    pub targets: Vec<usize>,
    /// Which size.
    pub size: Size,
    /// How it relates to the other one.
    pub relation: Relation,
    /// The part with the other size, and which it is.
    pub source: Option<(usize, Size)>,
    /// Factor for the other size.
    pub factor: f64,
    /// The size itself, without another one.
    pub value: Option<f64>,
}

/// How a [`Constraint`] limits a size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Relation {
    /// It is this.
    Is,
    /// It is this, and the same for all.
    Same,
    /// It is not larger.
    AtMost,
    /// It is not smaller.
    AtLeast,
}

/// A size that gives way.
#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    /// The parts that have the size.
    pub targets: Vec<usize>,
    /// Which size.
    pub size: Size,
    /// How far; `None` as far as necessary.
    pub limit: Option<f64>,
}

macro_rules! sizes {
    ($($name:ident $text:literal $about:literal,)*) => {
        /// A size, position or distance of a part of a diagram. Lengths are in
        /// millimetres, font sizes and margins in points.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Size {
            $(#[doc = $about] $name,)*
        }

        impl Size {
            /// Number of different sizes.
            pub const COUNT: usize = [$($text,)*].len();

            /// Reads `ST_ConstraintType`. `None` for sizes without an effect.
            pub fn from_name(name: &str) -> Option<Self> {
                match name {
                    $($text => Some(Self::$name),)*
                    _ => None,
                }
            }
        }
    };
}

sizes! {
    Width "w" "Width.",
    Height "h" "Height.",
    Left "l" "Left edge.",
    Top "t" "Top edge.",
    Right "r" "Right edge.",
    Bottom "b" "Bottom edge.",
    MiddleX "ctrX" "Middle between left and right.",
    MiddleY "ctrY" "Middle between top and bottom.",
    WidthChange "wOff" "What is added to the width.",
    HeightChange "hOff" "What is added to the height.",
    LeftShift "lOff" "What is added to the left edge.",
    TopShift "tOff" "What is added to the top edge.",
    RightShift "rOff" "What is added to the right edge.",
    BottomShift "bOff" "What is added to the bottom edge.",
    MiddleXShift "ctrXOff" "What is added to the horizontal middle.",
    MiddleYShift "ctrYOff" "What is added to the vertical middle.",
    PrimaryFont "primFontSz" "Font size of titles.",
    SecondaryFont "secFontSz" "Font size of list items.",
    LeftMargin "lMarg" "Space at the left of the text.",
    TopMargin "tMarg" "Space above the text.",
    RightMargin "rMarg" "Space at the right of the text.",
    BottomMargin "bMarg" "Space below the text.",
    Gap "sp" "Space between rows, or between a root and its branches.",
    SiblingGap "sibSp" "Space between siblings.",
    PairGap "secSibSp" "Space between the branches of a pair.",
    AlignShift "alignOff" "How far a root is moved from its end, in parts of it.",
    BendDistance "bendDist" "Distance of a bend from the end of a connector.",
    ConnectorLength "connDist" "Distance between connected parts.",
    StartPadding "begPad" "Space before a connector.",
    EndPadding "endPad" "Space after a connector.",
    Diameter "diam" "Diameter of a circle.",
    UserA "userA" "Used by formulas only.",
    UserB "userB" "Used by formulas only.",
    UserC "userC" "Used by formulas only.",
    UserD "userD" "Used by formulas only.",
    UserE "userE" "Used by formulas only.",
    UserF "userF" "Used by formulas only.",
    UserG "userG" "Used by formulas only.",
    UserH "userH" "Used by formulas only.",
    UserI "userI" "Used by formulas only.",
    UserJ "userJ" "Used by formulas only.",
    UserK "userK" "Used by formulas only.",
    UserL "userL" "Used by formulas only.",
    UserM "userM" "Used by formulas only.",
    UserN "userN" "Used by formulas only.",
    UserO "userO" "Used by formulas only.",
    UserP "userP" "Used by formulas only.",
    UserQ "userQ" "Used by formulas only.",
    UserR "userR" "Used by formulas only.",
    UserS "userS" "Used by formulas only.",
    UserT "userT" "Used by formulas only.",
    UserU "userU" "Used by formulas only.",
    UserV "userV" "Used by formulas only.",
    UserW "userW" "Used by formulas only.",
    UserX "userX" "Used by formulas only.",
    UserY "userY" "Used by formulas only.",
    UserZ "userZ" "Used by formulas only.",
}
