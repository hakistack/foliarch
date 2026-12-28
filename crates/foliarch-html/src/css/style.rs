//! What the properties of an element are once its style sheets are applied.

use std::collections::HashMap;
use std::rc::Rc;

use taffy::{
    AlignContent, AlignItems, Clear, FlexDirection, FlexWrap, Float, GridAutoFlow, GridPlacement,
    GridTemplateAreas, GridTemplateComponent, TrackSizingFunction,
};

use super::value::{Color, Image, Length};

/// A family of fonts in the order of preference.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Family {
    Named(String),
    Serif,
    Sans,
    Mono,
    /// What the system uses for its own texts.
    System,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum LineHeight {
    /// As high as the font says.
    Normal,
    /// Multiple of the font size of each element that inherits it.
    Number(f32),
    Px(f32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TextAlign {
    Start,
    End,
    Left,
    Right,
    Center,
    Justify,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TextTransform {
    None,
    Uppercase,
    Lowercase,
    Capitalize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WhiteSpace {
    Normal,
    NoWrap,
    Pre,
    PreWrap,
    PreLine,
}

impl WhiteSpace {
    /// Whether several blanks become one.
    pub fn collapses(self) -> bool {
        matches!(self, Self::Normal | Self::NoWrap | Self::PreLine)
    }

    /// Whether the ends of lines in the source are kept.
    pub fn keeps_lines(self) -> bool {
        matches!(self, Self::Pre | Self::PreWrap | Self::PreLine)
    }

    pub fn wraps(self) -> bool {
        !matches!(self, Self::NoWrap | Self::Pre)
    }
}

/// Where words can be divided if they are wider than a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WordBreak {
    /// Nowhere.
    Never,
    /// Anywhere, but the least width of the box stays that of the word.
    IfNeeded,
    /// Anywhere, and the box can be as narrow as a letter.
    Anywhere,
    /// Between all letters, even if the word fits in the next line.
    Always,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Hyphens {
    None,
    /// At soft hyphens.
    Manual,
    /// Where the language allows it.
    Auto,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ListStyle {
    None,
    Disc,
    Circle,
    Square,
    Decimal,
    DecimalZero,
    LowerAlpha,
    UpperAlpha,
    LowerRoman,
    UpperRoman,
    LowerGreek,
    Text(String),
}

/// Properties that elements take from the one around them.
#[derive(Clone, Debug)]
pub(crate) struct Text {
    pub families: Rc<[Family]>,
    pub size: f32,
    /// Whether the size does not come from that of a browser.
    pub is_absolute_size: bool,
    /// From 1 to 1000.
    pub weight: u16,
    pub italic: bool,
    /// Features of the font that are turned on or off.
    pub features: Rc<[([u8; 4], u32)]>,
    /// Whether small letters are drawn as smaller capital ones.
    pub small_caps: bool,
    pub color: Color,
    pub line_height: LineHeight,
    pub letter_spacing: f32,
    pub word_spacing: f32,
    pub align: TextAlign,
    /// Whether the alignment is also that of boxes, as with the old attribute `align`.
    pub moves_boxes: bool,
    pub align_last: Option<TextAlign>,
    pub indent: Length,
    pub transform: TextTransform,
    pub white_space: WhiteSpace,
    pub word_break: WordBreak,
    pub hyphens: Hyphens,
    /// Width of tabs in blanks.
    pub tab_size: f32,
    pub rtl: bool,
    pub visible: bool,
    pub list_style: ListStyle,
    pub list_inside: bool,
    pub list_image: Option<Rc<str>>,
    /// Pairs of quotation marks, the outermost first.
    pub quotes: Option<Rc<[(String, String)]>>,
    pub border_collapse: bool,
    pub border_spacing: [f32; 2],
    pub caption_below: bool,
    pub hides_empty_cells: bool,
    pub orphans: usize,
    pub widows: usize,
    /// Tag of the language.
    pub language: Option<Rc<str>>,
    /// Lines through and below the text of this element and those around it.
    pub decorations: Rc<[Decoration]>,
    /// Values of variables.
    pub variables: Rc<HashMap<String, String>>,
}

/// A line that goes with text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Decoration {
    pub place: DecorationPlace,
    pub style: LineStyle,
    pub color: Color,
    pub width: Option<f32>,
    /// Distance from the usual place of an underline.
    pub offset: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DecorationPlace {
    Under,
    Over,
    Through,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Display {
    None,
    Contents,
    Inline,
    Block,
    ListItem,
    FlowRoot,
    InlineBlock,
    Flex,
    InlineFlex,
    Grid,
    InlineGrid,
    Table,
    InlineTable,
    TableHead,
    TableBody,
    TableFoot,
    TableRow,
    TableCell,
    TableCaption,
    TableColumn,
    TableColumnGroup,
}

impl Display {
    /// Whether the box takes part in a line of text.
    pub fn is_inline(self) -> bool {
        matches!(
            self,
            Self::Inline
                | Self::InlineBlock
                | Self::InlineFlex
                | Self::InlineGrid
                | Self::InlineTable
        )
    }

    /// What it is in places that have no lines, such as flex containers.
    pub fn as_block(self) -> Self {
        match self {
            Self::Inline | Self::InlineBlock => Self::Block,
            Self::InlineFlex => Self::Flex,
            Self::InlineGrid => Self::Grid,
            Self::InlineTable => Self::Table,
            Self::TableHead
            | Self::TableBody
            | Self::TableFoot
            | Self::TableRow
            | Self::TableCell
            | Self::TableCaption
            | Self::TableColumn
            | Self::TableColumnGroup => Self::Block,
            other => other,
        }
    }

    /// Whether only a table gives it a meaning.
    pub fn is_table_part(self) -> bool {
        matches!(
            self,
            Self::TableHead
                | Self::TableBody
                | Self::TableFoot
                | Self::TableRow
                | Self::TableCell
                | Self::TableCaption
                | Self::TableColumn
                | Self::TableColumnGroup
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Position {
    Static,
    Relative,
    Absolute,
    Fixed,
    /// Only while the style is made, because nothing scrolls on paper.
    Sticky,
}

/// A width or height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Size {
    Auto,
    Length(Length),
    MinContent,
    MaxContent,
    FitContent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LineStyle {
    None,
    /// None, and stronger than others in tables whose borders are shared.
    Hidden,
    Solid,
    Dashed,
    Dotted,
    Double,
    Groove,
    Ridge,
    Inset,
    Outset,
    Wavy,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Border {
    /// Width even if there is no line.
    pub width: f32,
    pub style: LineStyle,
    /// None is the colour of the text.
    pub color: Option<Color>,
}

impl Border {
    pub const NONE: Self = Self {
        width: 3.0,
        style: LineStyle::None,
        color: None,
    };

    /// Width that it takes.
    pub fn used(self) -> f32 {
        match self.style {
            LineStyle::None | LineStyle::Hidden => 0.0,
            _ => self.width,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum BackgroundSize {
    Auto,
    Cover,
    Contain,
    Sides([Option<Length>; 2]),
}

/// An image behind the content of a box.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Background {
    pub image: Option<Image>,
    pub position: [Length; 2],
    pub size: BackgroundSize,
    pub repeats: [bool; 2],
}

impl Default for Background {
    fn default() -> Self {
        Self {
            image: None,
            position: [Length::ZERO; 2],
            size: BackgroundSize::Auto,
            repeats: [true; 2],
        }
    }
}

/// Part of a box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BoxPart {
    Border,
    Padding,
    Content,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Shadow {
    pub color: Option<Color>,
    pub offset: [f32; 2],
    pub blur: f32,
    pub spread: f32,
    pub is_inside: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum VerticalAlign {
    Baseline,
    Sub,
    Super,
    TextTop,
    TextBottom,
    Middle,
    Top,
    Bottom,
    /// Distance upwards; a fraction refers to the height of the line.
    Raised(Length),
}

/// A part of what `content` adds.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ContentPart {
    Text(String),
    Attribute(String),
    Image(String),
    Counter(String, ListStyle),
    Counters(String, String, ListStyle),
    /// Page on which the element is that a link names.
    PageOf(String),
    /// Text of the element that a link names.
    TextOf(String),
    /// Text of the element itself.
    Own,
    /// What `string-set` stored under a name.
    Stored(String, Stored),
    /// Fills the rest of the line with copies of a text.
    Leader(String),
    Quote {
        opens: bool,
        shows: bool,
    },
}

/// Which text counts for a page if elements on it store others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stored {
    First,
    Last,
    /// That of the pages before.
    Start,
    /// None on pages with an element that stores one.
    FirstExcept,
}

/// A step of `transform`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Transform {
    Move([Length; 2]),
    /// Maps a point: `x' = a x + c y + e` and `y' = b x + d y + f`.
    Matrix([f32; 6]),
}

impl Transform {
    /// Whether it does more than to move something.
    pub fn changes_shape(&self) -> bool {
        matches!(self, Self::Matrix(own) if own[..4] != [1.0, 0.0, 0.0, 1.0])
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BreakAround {
    Auto,
    /// Not here if there is another place.
    Avoid,
    Page,
    /// On a page to the left or right.
    Left,
    Right,
    /// In the next column, if there are any.
    Column,
}

/// Columns in a block.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Columns {
    pub width: Option<f32>,
    pub count: Option<usize>,
    /// The line between them.
    pub rule: Border,
    /// Whether each one is filled before the next one instead of giving all the same height.
    pub fills_first: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ObjectFit {
    Fill,
    Contain,
    Cover,
    None,
    ScaleDown,
}

/// The properties of one element.
#[derive(Clone, Debug)]
pub(crate) struct Style {
    pub text: Text,
    pub display: Display,
    pub position: Position,
    pub float: Float,
    pub clear: Clear,
    /// Distances from the top, right, bottom and left; none for `auto`. So are the
    /// margins.
    pub inset: [Option<Length>; 4],
    pub z_index: Option<i32>,
    pub width: Size,
    pub height: Size,
    pub min_width: Size,
    pub min_height: Size,
    pub max_width: Size,
    pub max_height: Size,
    pub aspect_ratio: Option<f32>,
    pub border_box: bool,
    pub margin: [Option<Length>; 4],
    pub padding: [Length; 4],
    pub border: [Border; 4],
    /// Width and height of the round corners, from the top left one clockwise.
    pub radius: [[Length; 2]; 4],
    /// Whether what is outside of the box is cut off, from left to right and from top to
    /// bottom.
    pub clips: [bool; 2],
    pub ellipsis: bool,
    pub background_color: Option<Color>,
    /// The topmost first.
    pub backgrounds: Vec<Background>,
    pub background_clip: BoxPart,
    pub background_origin: BoxPart,
    pub shadows: Vec<Shadow>,
    pub outline: Border,
    pub outline_offset: f32,
    pub opacity: f32,
    pub transform: Vec<Transform>,
    /// What `translate`, `rotate` and `scale` do before it.
    pub moves: [Option<Transform>; 3],
    pub transform_origin: [Length; 2],
    pub vertical_align: VerticalAlign,
    /// Places of the lines that the element adds to its text.
    pub decoration_places: Vec<DecorationPlace>,
    pub decoration_style: LineStyle,
    pub decoration_color: Option<Color>,
    pub decoration_width: Option<f32>,
    pub decoration_offset: Option<f32>,
    /// None for `normal` and `none`.
    pub content: Option<Vec<ContentPart>>,
    /// Texts that the element stores under names.
    pub string_set: Vec<(String, Vec<ContentPart>)>,
    pub counter_reset: Vec<(String, i32)>,
    pub counter_set: Vec<(String, i32)>,
    pub counter_increment: Vec<(String, i32)>,
    pub flex_direction: FlexDirection,
    pub flex_wrap: FlexWrap,
    pub flex_grow: f32,
    pub flex_shrink: f32,
    /// None for `content`.
    pub flex_basis: Option<Size>,
    pub order: i32,
    pub align_items: AlignItems,
    pub align_self: Option<AlignItems>,
    pub align_content: AlignContent,
    pub justify_items: AlignItems,
    pub justify_self: Option<AlignItems>,
    pub justify_content: AlignContent,
    /// Between columns and between rows; none for `normal`.
    pub gap: [Option<Length>; 2],
    pub columns: Columns,
    /// Whether it goes across all columns.
    pub spans_columns: bool,
    pub grid_columns: Tracks,
    pub grid_rows: Tracks,
    pub grid_auto_columns: Vec<TrackSizingFunction>,
    pub grid_auto_rows: Vec<TrackSizingFunction>,
    pub grid_auto_flow: GridAutoFlow,
    pub grid_areas: Option<GridTemplateAreas<String>>,
    /// First and last line of the columns and of the rows.
    pub grid_column: [GridPlacement<String>; 2],
    pub grid_row: [GridPlacement<String>; 2],
    pub fixed_table: bool,
    pub break_before: BreakAround,
    pub break_after: BreakAround,
    pub break_inside_avoid: bool,
    /// Name of the kind of page.
    pub page: Option<Rc<str>>,
    pub object_fit: ObjectFit,
    pub object_position: [Length; 2],
}

/// Columns or rows of a grid with the names of the lines between them.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Tracks {
    pub tracks: Vec<GridTemplateComponent<String>>,
    pub names: Vec<Vec<String>>,
}

impl Style {
    /// What every property is if no style sheet says anything.
    pub fn initial() -> Self {
        Self::with(Text {
            families: Rc::new([Family::Serif]),
            size: 16.0,
            is_absolute_size: false,
            weight: 400,
            italic: false,
            features: Rc::new([]),
            small_caps: false,
            color: Color::BLACK,
            line_height: LineHeight::Normal,
            letter_spacing: 0.0,
            word_spacing: 0.0,
            align: TextAlign::Start,
            moves_boxes: false,
            align_last: None,
            indent: Length::ZERO,
            transform: TextTransform::None,
            white_space: WhiteSpace::Normal,
            word_break: WordBreak::Never,
            hyphens: Hyphens::Manual,
            tab_size: 8.0,
            rtl: false,
            visible: true,
            list_style: ListStyle::Disc,
            list_inside: false,
            list_image: None,
            quotes: None,
            border_collapse: false,
            border_spacing: [0.0; 2],
            caption_below: false,
            hides_empty_cells: false,
            orphans: 2,
            widows: 2,
            language: None,
            decorations: Rc::new([]),
            variables: Rc::default(),
        })
    }

    /// That of an element inside of another one, before its own properties.
    pub fn inside(parent: &Self) -> Self {
        Self::with(parent.text.clone())
    }

    fn with(text: Text) -> Self {
        let middle = [Length::fraction(0.5); 2];
        Self {
            text,
            display: Display::Inline,
            position: Position::Static,
            float: Float::None,
            clear: Clear::None,
            inset: [None; 4],
            z_index: None,
            width: Size::Auto,
            height: Size::Auto,
            min_width: Size::Auto,
            min_height: Size::Auto,
            max_width: Size::Auto,
            max_height: Size::Auto,
            aspect_ratio: None,
            border_box: false,
            margin: [Some(Length::ZERO); 4],
            padding: [Length::ZERO; 4],
            border: [Border::NONE; 4],
            radius: [[Length::ZERO; 2]; 4],
            clips: [false; 2],
            ellipsis: false,
            background_color: Some(Color::NONE),
            backgrounds: Vec::new(),
            background_clip: BoxPart::Border,
            background_origin: BoxPart::Padding,
            shadows: Vec::new(),
            outline: Border::NONE,
            outline_offset: 0.0,
            opacity: 1.0,
            transform: Vec::new(),
            moves: [None; 3],
            transform_origin: middle,
            vertical_align: VerticalAlign::Baseline,
            decoration_places: Vec::new(),
            decoration_style: LineStyle::Solid,
            decoration_color: None,
            decoration_width: None,
            decoration_offset: None,
            content: None,
            string_set: Vec::new(),
            counter_reset: Vec::new(),
            counter_set: Vec::new(),
            counter_increment: Vec::new(),
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::NoWrap,
            flex_grow: 0.0,
            flex_shrink: 1.0,
            flex_basis: Some(Size::Auto),
            order: 0,
            align_items: AlignItems::NORMAL,
            align_self: None,
            align_content: AlignContent::NORMAL,
            justify_items: AlignItems::NORMAL,
            justify_self: None,
            justify_content: AlignContent::NORMAL,
            gap: [None; 2],
            columns: Columns {
                width: None,
                count: None,
                rule: Border::NONE,
                fills_first: false,
            },
            spans_columns: false,
            grid_columns: Tracks::default(),
            grid_rows: Tracks::default(),
            grid_auto_columns: Vec::new(),
            grid_auto_rows: Vec::new(),
            grid_auto_flow: GridAutoFlow::Row,
            grid_areas: None,
            grid_column: [GridPlacement::Auto, GridPlacement::Auto],
            grid_row: [GridPlacement::Auto, GridPlacement::Auto],
            fixed_table: false,
            break_before: BreakAround::Auto,
            break_after: BreakAround::Auto,
            break_inside_avoid: false,
            page: None,
            object_fit: ObjectFit::Fill,
            object_position: middle,
        }
    }

    /// Sides of the border that take space: top, right, bottom and left.
    pub fn border_widths(&self) -> [f32; 4] {
        self.border.map(Border::used)
    }

    /// The steps that turn, move or resize it.
    pub fn transforms(&self) -> impl Iterator<Item = &Transform> {
        self.moves.iter().flatten().chain(&self.transform)
    }

    pub fn is_transformed(&self) -> bool {
        self.transforms().next().is_some()
    }

    /// Whether it is painted apart from what is around it, so that its content does not
    /// mix with other layers.
    pub fn is_own_layer(&self) -> bool {
        self.opacity < 1.0
            || self.is_transformed()
            || self.position == Position::Fixed
            || self.z_index.is_some() && self.position != Position::Static
    }

    pub fn is_out_of_flow(&self) -> bool {
        matches!(self.position, Position::Absolute | Position::Fixed)
    }
}
