//! Sizes and places of boxes without regard to pages. Taffy lays out blocks, flex
//! containers and grids; lines and tables are laid out here.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use foliarch_core::{Error, Result};
use taffy::prelude::{FromLength, TaffyAuto};
use taffy::{
    AvailableSpace, AxisStaticEdge, AxisStaticPosition, Baselines, BlockContext, Cache, CacheTree,
    CalcHandle, DetailedLayoutInfo, Dimension, Layout, LayoutBlockContainer, LayoutContainingBlock,
    LayoutFlexboxContainer, LayoutGridContainer, LayoutInput, LayoutOutput, LayoutPartialTree,
    LengthPercentage, LengthPercentageAuto, Line as Range, NodeId as Id, OofCandidate,
    OofCandidates, Overflow, Point, Rect, RequestedAxis, RunMode, ScrollableOverflow, SizingMode,
    TraversePartialTree,
};

use crate::assets::Assets;
use crate::boxes::{BoxId, Boxes, Inline, Kind};
use crate::css::sheet::FontFace;
use crate::css::style::{Display, Position, Size, Style, TextAlign};
use crate::css::value::Length;
use crate::fonts::Fonts;
use crate::line::{Available, BoxSize, Inner, Line, LineLayout, Prepared, prepare};
use crate::pages::Shape;
use crate::rows::Loads;
use crate::table::{Column, Grid, RowSizes, Shared, TableCell};
use crate::watch::Watch;

/// What the layout knows about a box.
pub(crate) struct Node {
    /// Boxes with the same style share it.
    style: Rc<taffy::Style<String>>,
    /// Results that can be asked for again.
    cache: Option<Box<Cache>>,
    pub layout: Layout,
    /// Boxes with places of their own that are placed by this one.
    pub hoisted: Vec<BoxId>,
    details: DetailedLayoutInfo<String>,
    prepared: Option<Rc<Prepared>>,
    /// Distance of the first line from the top.
    baseline: Option<f32>,
    /// Whether text goes around a box somewhere inside.
    has_floats: bool,
    pub lines: Rc<[Line]>,
    pub shared: Option<Rc<Shared>>,
    pub grid: Option<Rc<Grid>>,
    /// Heights of the rows of a long table for the last widths of its columns.
    pub sizes: Option<Rc<RowSizes>>,
    /// Widths that the columns of a table can have, once they are known.
    pub columns: Option<Rc<[Column]>>,
    /// Distance by which the content of a cell is lower.
    pub shift: f32,
}

impl Default for Node {
    fn default() -> Self {
        Self::new(Rc::default(), None)
    }
}

impl Node {
    fn new(style: Rc<taffy::Style<String>>, prepared: Option<Rc<Prepared>>) -> Self {
        Self {
            style,
            cache: None,
            layout: Layout::new(),
            hoisted: Vec::new(),
            details: DetailedLayoutInfo::None,
            prepared,
            baseline: None,
            has_floats: false,
            lines: Rc::new([]),
            shared: None,
            grid: None,
            sizes: None,
            columns: None,
            shift: 0.0,
        }
    }
}

pub(crate) struct Tree<'a, 'l> {
    pub boxes: &'a Boxes,
    pub nodes: Vec<Node>,
    pub fonts: &'a RefCell<Fonts<'l>>,
    /// Lengths that are neither pixels nor a fraction.
    lengths: Vec<Length>,
    pub watch: &'a Watch,
    /// Makes the rows of long tables.
    pub loader: Option<&'a dyn Loads>,
    /// Width of the page.
    pub page: f32,
    /// Why rows could not be made.
    pub failed: Option<Error>,
}

/// Turns styles into those of Taffy.
struct Converter {
    lengths: Vec<Length>,
}

impl Converter {
    fn length(&mut self, own: Length) -> LengthPercentage {
        match own.as_linear() {
            Some(own) if own.fraction == 0.0 => LengthPercentage::length(own.px),
            Some(own) if own.px == 0.0 => LengthPercentage::percent(own.fraction),
            _ => LengthPercentage::calc(self.calc(own)),
        }
    }

    /// A handle whose last bits are free, as Taffy needs them.
    fn calc(&mut self, own: Length) -> CalcHandle {
        self.lengths.push(own);
        CalcHandle::from_bits(self.lengths.len() as u64 * 8)
    }

    fn auto(&mut self, own: Option<Length>) -> LengthPercentageAuto {
        own.map_or(LengthPercentageAuto::AUTO, |own| self.length(own).into())
    }

    fn limit(&mut self, own: Size) -> LengthPercentageAuto {
        match own {
            Size::Length(own) => self.length(own).into(),
            // Limits by the content are rare; without them the box is as large as usual.
            _ => LengthPercentageAuto::AUTO,
        }
    }

    fn size(&mut self, own: Size) -> Dimension {
        match own {
            Size::Auto => Dimension::auto(),
            Size::Length(own) => match own.as_linear() {
                Some(own) if own.fraction == 0.0 => Dimension::length(own.px),
                Some(own) if own.px == 0.0 => Dimension::percent(own.fraction),
                _ => Dimension::calc(self.calc(own)),
            },
            Size::MinContent => Dimension::min_content(),
            Size::MaxContent => Dimension::max_content(),
            Size::FitContent => Dimension::fit_content(),
        }
    }

    fn style(&mut self, own: &Style, kind: &Kind) -> taffy::Style<String> {
        let [top, right, bottom, left] = own.margin.map(|side| self.auto(side));
        let margin = Rect {
            left,
            right,
            top,
            bottom,
        };
        let [top, right, bottom, left] = own.padding.map(|side| self.length(side));
        let padding = Rect {
            left,
            right,
            top,
            bottom,
        };
        let [top, right, bottom, left] = own.border_widths().map(LengthPercentage::length);
        let border = Rect {
            left,
            right,
            top,
            bottom,
        };
        let mut position = match own.position {
            Position::Static => taffy::Position::Static,
            Position::Relative | Position::Sticky => taffy::Position::Relative,
            Position::Absolute | Position::Fixed => taffy::Position::Absolute,
        };
        let mut inset = Rect::auto();
        if position != taffy::Position::Static {
            let [top, right, bottom, left] = own.inset.map(|side| self.auto(side));
            inset = Rect {
                left,
                right,
                top,
                bottom,
            };
        } else if own.is_transformed() {
            // Boxes inside of it are placed by it.
            position = taffy::Position::Relative;
        }
        let is_apart = matches!(
            own.display,
            Display::FlowRoot | Display::TableCell | Display::InlineBlock
        );
        let display = match kind {
            Kind::Flex => taffy::Display::Flex,
            Kind::Grid => taffy::Display::Grid,
            _ if is_apart => taffy::Display::FlowRoot,
            _ => taffy::Display::Block,
        };
        let clips = |clips: bool| {
            if clips {
                Overflow::Hidden
            } else {
                Overflow::Visible
            }
        };
        let ratio = match kind {
            Kind::Image(_) | Kind::Code(_) => None,
            _ => own.aspect_ratio,
        };
        let line = |[start, end]: &[taffy::GridPlacement<String>; 2]| Range {
            start: start.clone(),
            end: end.clone(),
        };
        taffy::Style {
            display,
            item_is_table: matches!(kind, Kind::Table(_)),
            item_is_replaced: matches!(kind, Kind::Image(_) | Kind::Code(_)),
            box_sizing: match own.border_box {
                true => taffy::BoxSizing::BorderBox,
                false => taffy::BoxSizing::ContentBox,
            },
            direction: match own.text.rtl {
                true => taffy::Direction::Rtl,
                false => taffy::Direction::Ltr,
            },
            overflow: Point {
                x: clips(own.clips[0]),
                y: clips(own.clips[1]),
            },
            text_align: match (own.text.moves_boxes, own.text.align) {
                (true, TextAlign::Left) => taffy::TextAlign::LegacyLeft,
                (true, TextAlign::Right) => taffy::TextAlign::LegacyRight,
                (true, TextAlign::Center) => taffy::TextAlign::LegacyCenter,
                _ => taffy::TextAlign::Auto,
            },
            float: own.float,
            clear: own.clear,
            position,
            inset,
            size: taffy::Size {
                width: self.size(own.width),
                height: self.size(own.height),
            },
            min_size: taffy::Size {
                width: self.limit(own.min_width),
                height: self.limit(own.min_height),
            },
            max_size: taffy::Size {
                width: self.limit(own.max_width),
                height: self.limit(own.max_height),
            },
            aspect_ratio: ratio,
            margin,
            padding,
            border,
            align_items: own.align_items,
            align_self: own.align_self,
            justify_items: own.justify_items,
            justify_self: own.justify_self,
            align_content: own.align_content,
            justify_content: own.justify_content,
            gap: taffy::Size {
                width: self.length(own.gap[0].unwrap_or(Length::ZERO)),
                height: self.length(own.gap[1].unwrap_or(Length::ZERO)),
            },
            flex_direction: own.flex_direction,
            flex_wrap: own.flex_wrap,
            flex_basis: match own.flex_basis {
                Some(basis) => self.size(basis),
                None => Dimension::content(),
            },
            flex_grow: own.flex_grow,
            flex_shrink: own.flex_shrink,
            grid_template_rows: own.grid_rows.tracks.clone(),
            grid_template_columns: own.grid_columns.tracks.clone(),
            grid_auto_rows: own.grid_auto_rows.clone(),
            grid_auto_columns: own.grid_auto_columns.clone(),
            grid_auto_flow: own.grid_auto_flow,
            grid_template_areas: own.grid_areas.clone(),
            grid_template_column_names: own.grid_columns.names.clone(),
            grid_template_row_names: own.grid_rows.names.clone(),
            grid_row: line(&own.grid_row),
            grid_column: line(&own.grid_column),
            ..taffy::Style::default()
        }
    }
}

impl<'a, 'l> Tree<'a, 'l> {
    pub fn new(
        boxes: &'a Boxes,
        fonts: &'a RefCell<Fonts<'l>>,
        faces: &[FontFace],
        assets: &mut Assets,
        watch: &'a Watch,
    ) -> Result<Self> {
        let mut prepare = |inline: &Inline| {
            let fonts = &mut fonts.borrow_mut();
            prepare(inline, fonts, faces, assets)
        };
        let mut own = Self::grown(boxes, Vec::new(), fonts, &mut prepare, watch)?;
        own.find_floats([boxes.root]);
        Ok(own)
    }

    /// A tree whose long tables get the rows that they need. The first boxes can have their
    /// layout already.
    pub fn with_rows(
        boxes: &'a Boxes,
        nodes: Vec<Node>,
        fonts: &'a RefCell<Fonts<'l>>,
        loader: &'a dyn Loads,
        watch: &'a Watch,
    ) -> Result<Self> {
        let mut prepare = |inline: &Inline| loader.prepare(inline, &mut fonts.borrow_mut());
        let mut own = Self::grown(boxes, nodes, fonts, &mut prepare, watch)?;
        own.loader = Some(loader);
        Ok(own)
    }

    fn grown(
        boxes: &'a Boxes,
        mut nodes: Vec<Node>,
        fonts: &'a RefCell<Fonts<'l>>,
        prepare: &mut dyn FnMut(&Inline) -> Result<Prepared>,
        watch: &'a Watch,
    ) -> Result<Self> {
        let mut converter = Converter {
            lengths: Vec::new(),
        };
        let base = nodes.len();
        nodes.reserve_exact(boxes.all.len() - base);
        let mut styles = HashMap::new();
        for own in &boxes.all[base..] {
            let prepared = match &own.kind {
                Kind::Inline(inline) => {
                    watch.check()?;
                    Some(Rc::new(prepare(inline)?))
                }
                _ => None,
            };
            // What the style depends on besides the one of the box.
            let class = match own.kind {
                Kind::Flex => 1,
                Kind::Grid => 2,
                Kind::Table(_) => 3,
                Kind::Image(_) | Kind::Code(_) => 4,
                Kind::Block | Kind::Inline(_) | Kind::Columns(_) => 0,
            };
            let style = styles
                .entry((Rc::as_ptr(&own.style), class))
                .or_insert_with(|| Rc::new(converter.style(&own.style, &own.kind)));
            nodes.push(Node::new(style.clone(), prepared));
        }
        let mut own = Self {
            boxes,
            nodes,
            fonts,
            lengths: converter.lengths,
            watch,
            loader: None,
            page: 0.0,
            failed: None,
        };
        for (index, this) in boxes.all.iter().enumerate().skip(base) {
            if let Kind::Table(table) = &this.kind {
                let mut shared = None;
                if this.style.text.border_collapse {
                    let styles = |cell: BoxId| boxes.all[cell].style.clone();
                    shared = Some(Rc::new(Shared::new(table, &this.style, styles)?));
                }
                own.fit_cells(&table.cells, shared.as_deref());
                own.nodes[index].shared = shared;
            }
        }
        Ok(own)
    }

    /// Finds out in which of some boxes text goes around others.
    pub fn find_floats(&mut self, from: impl IntoIterator<Item = BoxId>) {
        let boxes = self.boxes;
        let mut open: Vec<_> = from.into_iter().map(|id| (id, false)).collect();
        let nodes = &mut self.nodes;
        while let Some((id, is_done)) = open.pop() {
            let own = &boxes.all[id];
            if is_done {
                let is_float =
                    |id: &BoxId| boxes.all[*id].style.float.is_floated() || nodes[*id].has_floats;
                let in_line = match &own.kind {
                    Kind::Inline(inline) => inline
                        .pieces
                        .iter()
                        .any(|(_, piece)| matches!(piece, crate::boxes::Piece::Float(_))),
                    Kind::Table(table) => table.has_floats,
                    _ => false,
                };
                nodes[id].has_floats = in_line || own.children.iter().any(is_float);
                continue;
            }
            open.push((id, true));
            open.extend(own.children.iter().map(|id| (*id, false)));
        }
    }

    /// The columns and rows say how large a cell is, and lines that it shares take space.
    pub fn fit_cells(&mut self, cells: &[TableCell], shared: Option<&Shared>) {
        let mut styles = HashMap::new();
        // Addresses of styles count, so none of them goes away before the end.
        let mut before = Vec::new();
        for cell in cells {
            let border = shared.map(|own| own.around(cell));
            let own = &mut self.nodes[cell.index].style;
            let key = (Rc::as_ptr(own), border.map(|own| own.map(f32::to_bits)));
            let style = styles.entry(key).or_insert_with(|| {
                let mut style = taffy::Style::clone(own);
                if let Some(border) = border {
                    let [top, right, bottom, left] = border.map(LengthPercentage::from_length);
                    style.border = Rect {
                        left,
                        right,
                        top,
                        bottom,
                    };
                }
                style.margin = Rect::zero();
                style.size = taffy::Size::auto();
                style.min_size = taffy::Size::auto();
                style.max_size = taffy::Size::auto();
                before.push(own.clone());
                Rc::new(style)
            });
            *own = style.clone();
        }
    }

    /// Lays out the whole tree in an area whose height matters only to boxes that are placed
    /// in it.
    pub fn run(&mut self, [width, height]: [f32; 2]) {
        let space = taffy::Size {
            width: AvailableSpace::Definite(width),
            height: AvailableSpace::Definite(height),
        };
        let root = self.boxes.root;
        let style = &mut self.nodes[root].style;
        if !matches!(self.boxes.all[root].kind, Kind::Block) && style.size.width.is_auto() {
            let style = Rc::make_mut(style);
            // Blocks fill the page on their own.
            let own = &self.boxes.all[root].style;
            let sides = [1, 3].map(|side| own.margin[side].map_or(0.0, |own| own.at(width)));
            style.box_sizing = taffy::BoxSizing::BorderBox;
            style.size.width = Dimension::length((width - sides[0] - sides[1]).max(0.0));
        }
        self.page = width;
        taffy::compute_root_layout(self, Id::from(root), space);
        self.place_markers(vec![root]);
        self.finish(0);
    }

    /// Lays out the signs of lists in some boxes.
    pub fn place_markers(&mut self, mut inside: Vec<BoxId>) {
        while let Some(id) = inside.pop() {
            if let Some(crate::boxes::Marker::Box(marker)) = self.boxes.all[id].marker.as_deref() {
                let output = self.lay(*marker, None, None, self.page);
                self.nodes[*marker].layout.size = output.size;
            }
            inside.extend(&self.boxes.all[id].children);
            inside.extend(&self.nodes[id].hoisted);
            if let Kind::Inline(inline) = &self.boxes.all[id].kind {
                inside.extend(inline.pieces.iter().filter_map(|(_, piece)| match piece {
                    crate::boxes::Piece::Box(id, _) | crate::boxes::Piece::Float(id) => Some(*id),
                    _ => None,
                }));
            }
        }
    }

    /// Drops what only the layout needs, from a box on. Only the places count from here on.
    pub fn finish(&mut self, base: usize) {
        for node in &mut self.nodes[base..] {
            node.cache = None;
            node.sizes = None;
            if let Some(prepared) = node.prepared.as_mut().and_then(Rc::get_mut) {
                prepared.atoms = Vec::new();
            }
        }
    }

    /// Drops the results for a box and all that is inside of it, which only make asking again
    /// faster.
    pub fn forget(&mut self, id: BoxId) {
        let boxes = self.boxes;
        let mut open = vec![id];
        while let Some(id) = open.pop() {
            self.nodes[id].cache = None;
            let own = &boxes.all[id];
            open.extend(&own.children);
            if let Kind::Inline(inline) = &own.kind {
                open.extend(inline.pieces.iter().filter_map(|(_, piece)| match piece {
                    crate::boxes::Piece::Box(id, _) | crate::boxes::Piece::Float(id) => Some(*id),
                    _ => None,
                }));
            }
        }
    }

    /// Distance of the last line of a box from its top, once it has its layout.
    fn last_baseline(&self, id: BoxId) -> Option<f32> {
        let node = &self.nodes[id];
        match self.boxes.all[id].kind {
            Kind::Block => {
                let children = self.boxes.all[id].children.iter().rev();
                let mut inside = children.filter(|id| {
                    let style = &self.boxes.all[**id].style;
                    !style.is_out_of_flow() && !style.float.is_floated()
                });
                inside.find_map(|id| {
                    Some(self.nodes[*id].layout.location.y + self.last_baseline(*id)?)
                })
            }
            Kind::Inline(_) => node.lines.last().map(|line| line.top + line.baseline),
            Kind::Flex | Kind::Grid | Kind::Table(_) => node.baseline,
            Kind::Columns(_) | Kind::Image(_) | Kind::Code(_) => None,
        }
    }

    /// The results of the layout, which the pages need.
    pub fn into_nodes(self) -> Result<Vec<Node>> {
        self.failed.map_or(Ok(self.nodes), Err)
    }

    /// Width of the tree if no line is divided.
    pub fn widest(&mut self) -> f32 {
        let space = taffy::Size {
            width: AvailableSpace::MaxContent,
            height: AvailableSpace::MaxContent,
        };
        taffy::compute_root_layout(self, Id::from(self.boxes.root), space);
        self.nodes[self.boxes.root].layout.size.width
    }

    /// Lays out a box with a width or height that is given, as far as it is, or else as wide
    /// as its content if there is room.
    pub fn lay(
        &mut self,
        id: BoxId,
        width: Option<f32>,
        height: Option<f32>,
        basis: f32,
    ) -> LayoutOutput {
        let inputs = LayoutInput {
            run_mode: RunMode::PerformLayout,
            sizing_mode: SizingMode::InherentSize,
            axis: RequestedAxis::Both,
            known_dimensions: taffy::Size { width, height },
            known_dimensions_are_definite: taffy::Size {
                width: true,
                height: true,
            },
            parent_size: taffy::Size {
                width: Some(basis),
                height: None,
            },
            available_space: taffy::Size {
                width: AvailableSpace::Definite(width.unwrap_or(basis)),
                height: AvailableSpace::MaxContent,
            },
            vertical_margins_are_collapsible: Range::FALSE,
        };
        let output = self.compute(id, inputs, None);
        self.keep(id, &output, basis);
        output
    }

    /// Stores the size of a box that is placed here and not by Taffy.
    fn keep(&mut self, id: BoxId, output: &LayoutOutput, basis: f32) {
        let own = self.edges_of(id, basis);
        let layout = &mut self.nodes[id].layout;
        layout.size = output.size;
        (layout.padding, layout.border) = own;
    }

    fn edges_of(&self, id: BoxId, basis: f32) -> (Rect<f32>, Rect<f32>) {
        let style = &self.nodes[id].style;
        let resolve = |own: LengthPercentage| self.resolve(own, basis);
        (style.padding.map(resolve), style.border.map(resolve))
    }

    fn resolve(&self, own: LengthPercentage, basis: f32) -> f32 {
        let own = LengthPercentageAuto::from(own);
        own.resolve_to_option(basis, |handle, basis| {
            self.resolve_calc_value(handle, basis)
        })
        .unwrap_or(0.0)
    }

    pub fn put(&mut self, id: BoxId, x: f32, y: f32) {
        self.nodes[id].layout.location = Point { x, y };
    }

    pub fn compute(
        &mut self,
        id: BoxId,
        inputs: LayoutInput,
        context: Option<&mut BlockContext<'_>>,
    ) -> LayoutOutput {
        if self.watch.is_over() {
            return LayoutOutput::HIDDEN;
        }
        let node = Id::from(id);
        // Text beside a box in the same block depends on more than these inputs.
        let depends = context
            .as_ref()
            .is_some_and(|context| context.has_floats() || self.nodes[id].has_floats);
        let run = |tree: &mut Self, _: Id, inputs: LayoutInput| {
            let boxes = tree.boxes;
            let mut output = match &boxes.all[id].kind {
                Kind::Flex => taffy::compute_flexbox_layout(tree, node, inputs),
                Kind::Grid => taffy::compute_grid_layout(tree, node, inputs),
                Kind::Table(table) => tree.table(id, table, inputs),
                Kind::Inline(_) => tree.inline(id, inputs, context),
                Kind::Columns(style) => tree.columns(id, style, inputs),
                Kind::Image(image) => tree.image(id, image.size, image.ratio, inputs),
                Kind::Code(code) => {
                    let (size, ratio) = crate::assets::code_size(code);
                    tree.image(id, size, ratio, inputs)
                }
                Kind::Block if tree.nodes[id].style.display == taffy::Display::FlowRoot => {
                    taffy::compute_block_layout(tree, node, inputs, None)
                }
                Kind::Block => taffy::compute_block_layout(tree, node, inputs, context),
            };
            if inputs.run_mode == RunMode::PerformLayout {
                tree.nodes[id].baseline = output.baselines.first;
                taffy::compute_oof_layout(tree, node, &mut output);
            }
            output
        };
        match depends {
            true => run(self, node, inputs),
            false => taffy::compute_cached_layout(self, node, inputs, run),
        }
    }

    /// Content in columns. Where each one ends is only known with the pages, so the height is
    /// the least that they can have.
    fn columns(&mut self, id: BoxId, style: &Style, inputs: LayoutInput) -> LayoutOutput {
        let content = self.boxes.all[id].children[0];
        let known = inputs.known_dimensions;
        let given = known.width.or(match inputs.available_space.width {
            AvailableSpace::Definite(width) => Some(width),
            _ => None,
        });
        let Some(width) = given else {
            let inputs = LayoutInput {
                known_dimensions: taffy::Size::NONE,
                ..inputs
            };
            let own = self.compute(content, inputs, None).size;
            let shape = Shape::new(style, 0.0);
            let count = style.columns.count.unwrap_or(1).min(shape.count.max(1)) as f32;
            let column = own.width.max(style.columns.width.unwrap_or(0.0));
            return LayoutOutput::from_outer_size(taffy::Size {
                width: column * count + shape.gap * (count - 1.0),
                height: own.height / count,
            });
        };
        let shape = Shape::new(style, width);
        let height = self
            .lay(content, Some(shape.width), None, shape.width)
            .size
            .height;
        self.put(content, 0.0, 0.0);
        LayoutOutput::from_outer_size(taffy::Size {
            width,
            height: known.height.unwrap_or(height / shape.count as f32),
        })
    }

    /// Lines of text. The box has neither border nor padding, unless it stands for an image.
    fn inline(
        &mut self,
        id: BoxId,
        inputs: LayoutInput,
        mut context: Option<&mut BlockContext<'_>>,
    ) -> LayoutOutput {
        let boxes = self.boxes;
        let Kind::Inline(inline) = &boxes.all[id].kind else {
            return LayoutOutput::HIDDEN;
        };
        let Some(prepared) = self.nodes[id].prepared.clone() else {
            return LayoutOutput::HIDDEN;
        };
        let basis = inputs.parent_size.width.unwrap_or(0.0);
        let (padding, border) = self.edges_of(id, basis);
        let sides = padding + border;
        let around = sides.left + sides.right;
        let given = inputs.known_dimensions.width.map(|width| width - around);
        let available = match (given, inputs.available_space.width) {
            (Some(width), _) => Available::Px(width.max(0.0)),
            (None, AvailableSpace::MinContent) => Available::Least,
            (None, AvailableSpace::MaxContent) => Available::Most,
            (None, AvailableSpace::Definite(width)) => Available::Px((width - around).max(0.0)),
        };
        let is_final = inputs.run_mode == RunMode::PerformLayout;
        if let Some(context) = context.as_deref_mut() {
            context.apply_content_box_inset(taffy::FloatInsets::ZERO);
        }
        let fonts = self.fonts;
        let mut placer = Placer {
            tree: self,
            candidates: OofCandidates::new(),
            inside: HashMap::new(),
            offset: [sides.left, sides.top],
            is_final,
            basis: match available {
                Available::Px(width) => Some(width),
                _ => None,
            },
        };
        let layout = LineLayout {
            inline,
            prepared: &prepared,
            fonts,
            inner: &mut placer,
            basis: match available {
                Available::Px(width) => width,
                _ => 0.0,
            },
        };
        let lines = layout.run(available, context, is_final);
        let candidates = placer.candidates;
        let baseline = |line: Option<&Line>| line.map(|line| line.top + line.baseline + sides.top);
        let baselines = Baselines {
            first: baseline(lines.lines.first()),
            last: baseline(lines.lines.last()),
        };
        let height = lines.height + sides.top + sides.bottom;
        let size = taffy::Size {
            width: inputs.known_dimensions.width.unwrap_or(match available {
                Available::Px(room) if lines.lines.len() > 1 || lines.width > room => {
                    lines.width.max(room.min(lines.width.max(room))) + around
                }
                _ => lines.width + around,
            }),
            height: inputs.known_dimensions.height.unwrap_or(height),
        };
        if is_final {
            self.nodes[id].lines = lines.lines.into();
        }
        LayoutOutput {
            oof_candidates: candidates,
            ..LayoutOutput::from_sizes_and_baselines(size, ScrollableOverflow::ZERO, baselines)
        }
    }

    /// An image, whose sides keep their ratio unless both are given.
    fn image(
        &mut self,
        id: BoxId,
        natural: [Option<f32>; 2],
        ratio: Option<f32>,
        inputs: LayoutInput,
    ) -> LayoutOutput {
        let style = self.boxes.all[id].style.clone();
        let basis = inputs.parent_size.width.unwrap_or(0.0);
        let (padding, border) = self.edges_of(id, basis);
        let sides = padding + border;
        let around = [sides.left + sides.right, sides.top + sides.bottom];
        let parent = [inputs.parent_size.width, inputs.parent_size.height];
        // Sizes of the content.
        let resolve = |size: Size, axis: usize| match size {
            Size::Length(length) => {
                let own = length
                    .fixed()
                    .or_else(|| parent[axis].map(|own| length.at(own)))?;
                let inner = if style.border_box {
                    own - around[axis]
                } else {
                    own
                };
                Some(inner.max(0.0))
            }
            _ => None,
        };
        let ratio = style.aspect_ratio.or(ratio).filter(|ratio| *ratio > 0.0);
        let known = [
            inputs.known_dimensions.width.map(|own| own - around[0]),
            inputs.known_dimensions.height.map(|own| own - around[1]),
        ];
        let is_content = inputs.sizing_mode == SizingMode::ContentSize;
        let asked = match is_content {
            true => known,
            false => [
                known[0].or_else(|| resolve(style.width, 0)),
                known[1].or_else(|| resolve(style.height, 1)),
            ],
        };
        let fallback = [natural[0].unwrap_or(300.0), natural[1].unwrap_or(150.0)];
        let mut size = match (asked, ratio) {
            ([Some(width), Some(height)], _) => [width, height],
            ([Some(width), None], Some(ratio)) => [width, width / ratio],
            ([None, Some(height)], Some(ratio)) => [height * ratio, height],
            ([Some(width), None], None) => [width, fallback[1]],
            ([None, Some(height)], None) => [fallback[0], height],
            ([None, None], Some(ratio)) => match natural {
                [Some(width), _] => [width, width / ratio],
                [None, Some(height)] => [height * ratio, height],
                // It takes the width that there is, as in browsers.
                [None, None] => {
                    let width = match inputs.available_space.width {
                        AvailableSpace::Definite(width) => (width - around[0]).max(0.0),
                        _ => fallback[0],
                    };
                    [width, width / ratio]
                }
            },
            ([None, None], None) => fallback,
        };
        if !is_content {
            let most = [resolve(style.max_width, 0), resolve(style.max_height, 1)];
            let least = [resolve(style.min_width, 0), resolve(style.min_height, 1)];
            for (axis, limits) in [(0, [most[0], least[0]]), (1, [most[1], least[1]])] {
                if known[axis].is_some() {
                    continue;
                }
                let before = size[axis];
                let [most, least] = limits;
                size[axis] = most.map_or(before, |most| before.min(most));
                size[axis] = least.map_or(size[axis], |least| size[axis].max(least));
                let other = 1 - axis;
                if size[axis] != before && asked[other].is_none() && before > 0.0 && ratio.is_some()
                {
                    size[other] *= size[axis] / before;
                }
            }
        }
        LayoutOutput::from_outer_size(taffy::Size {
            width: size[0] + around[0],
            height: size[1] + around[1],
        })
    }
}

/// Places the boxes in lines.
struct Placer<'t, 'a, 'l> {
    tree: &'t mut Tree<'a, 'l>,
    candidates: OofCandidates,
    /// Those from inside of boxes in the lines that have no place yet.
    inside: HashMap<BoxId, OofCandidates>,
    offset: [f32; 2],
    is_final: bool,
    /// Width that percentages refer to.
    basis: Option<f32>,
}

impl Inner for Placer<'_, '_, '_> {
    fn measure(&mut self, id: BoxId, available: Available) -> BoxSize {
        let style = self.tree.boxes.all[id].style.clone();
        let basis = self.basis.unwrap_or(0.0);
        let [top, right, bottom, left] =
            style.margin.map(|own| own.map_or(0.0, |own| own.at(basis)));
        let is_block = matches!(self.tree.boxes.all[id].kind, Kind::Block);
        let inputs = LayoutInput {
            run_mode: match available {
                // The last line of a block needs the places of all.
                Available::Px(_) if self.is_final || is_block => RunMode::PerformLayout,
                _ if self.is_final => RunMode::PerformLayout,
                _ => RunMode::ComputeSize,
            },
            sizing_mode: SizingMode::InherentSize,
            axis: RequestedAxis::Both,
            known_dimensions: taffy::Size::NONE,
            known_dimensions_are_definite: taffy::Size {
                width: true,
                height: true,
            },
            parent_size: taffy::Size {
                width: self.basis,
                height: None,
            },
            available_space: taffy::Size {
                width: match available {
                    Available::Least => AvailableSpace::MinContent,
                    Available::Most => AvailableSpace::MaxContent,
                    Available::Px(_) => AvailableSpace::Definite((basis - left - right).max(0.0)),
                },
                height: AvailableSpace::MaxContent,
            },
            vertical_margins_are_collapsible: Range::FALSE,
        };
        let mut output = self.tree.compute(id, inputs, None);
        if self.is_final {
            let inside = output.oof_candidates.take();
            if !inside.is_empty() {
                self.inside.insert(id, inside);
            }
            self.tree.keep(id, &output, basis);
            self.tree.nodes[id].layout.margin = Rect {
                left,
                right,
                top,
                bottom,
            };
        }
        // The last line of a block is on the line around it, but not if it hides anything.
        let own = &self.tree.boxes.all[id];
        let is_plain = matches!(own.kind, Kind::Block) && !style.clips[1];
        let line = match own.kind {
            _ if is_plain => match inputs.run_mode {
                RunMode::PerformLayout => self.tree.last_baseline(id),
                _ => output.baselines.first,
            },
            Kind::Flex | Kind::Grid | Kind::Table(_) => output.baselines.first,
            _ => None,
        };
        BoxSize {
            width: output.size.width + left + right,
            height: output.size.height + top + bottom,
            baseline: line.unwrap_or(output.size.height + bottom) + top,
        }
    }

    fn put(&mut self, id: BoxId, x: f32, y: f32) {
        let margin = self.tree.nodes[id].layout.margin;
        let style = &self.tree.boxes.all[id].style;
        let mut at = [
            x + margin.left + self.offset[0],
            y + margin.top + self.offset[1],
        ];
        if style.position == Position::Relative {
            let [top, right, bottom, left] = style.inset;
            let basis = self.basis.unwrap_or(0.0);
            let shift = |first: Option<Length>, second: Option<Length>, basis: f32| match first {
                Some(own) => own.at(basis),
                None => second.map_or(0.0, |own| -own.at(basis)),
            };
            at[0] += shift(left, right, basis);
            at[1] += shift(top, bottom, 0.0);
        }
        self.tree.put(id, at[0], at[1]);
        if let Some(mut inside) = self.inside.remove(&id) {
            inside.translate(Point { x: at[0], y: at[1] });
            self.candidates.append(&mut inside);
        }
    }

    fn put_absolute(&mut self, id: BoxId, x: f32, y: f32) {
        let at = |own: f32| AxisStaticPosition::from_edge(own, AxisStaticEdge::Start);
        self.candidates.push(OofCandidate {
            node: Id::from(id),
            order: 0,
            position: taffy::Position::Absolute,
            static_position: Point {
                x: at(x + self.offset[0]),
                y: at(y + self.offset[1]),
            },
        });
    }

    fn style(&self, id: BoxId) -> &Style {
        &self.tree.boxes.all[id].style
    }
}

impl Node {
    pub fn prepared(&self) -> Option<&Prepared> {
        self.prepared.as_deref()
    }

    /// Width and height of the border and the padding if they do not depend on anything.
    pub fn edges(&self, basis: f32) -> [f32; 2] {
        let sum = |a: LengthPercentage, b: LengthPercentage| {
            [a, b].map(|own| {
                let own = LengthPercentageAuto::from(own);
                own.resolve_to_option(basis, |_, _| 0.0).unwrap_or(0.0)
            })
        };
        let (padding, border) = (&self.style.padding, &self.style.border);
        let add = |a, b| sum(a, b).iter().sum::<f32>();
        [
            add(padding.left, padding.right) + add(border.left, border.right),
            add(padding.top, padding.bottom) + add(border.top, border.bottom),
        ]
    }
}

impl TraversePartialTree for Tree<'_, '_> {
    type ChildIter<'a>
        = std::iter::Map<std::slice::Iter<'a, BoxId>, fn(&BoxId) -> Id>
    where
        Self: 'a;

    fn child_ids(&self, id: Id) -> Self::ChildIter<'_> {
        self.boxes.all[usize::from(id)]
            .children
            .iter()
            .map(|id| Id::from(*id))
    }

    fn child_count(&self, id: Id) -> usize {
        self.boxes.all[usize::from(id)].children.len()
    }

    fn get_child_id(&self, id: Id, index: usize) -> Id {
        Id::from(self.boxes.all[usize::from(id)].children[index])
    }
}

impl LayoutPartialTree for Tree<'_, '_> {
    type CoreContainerStyle<'a>
        = &'a taffy::Style<String>
    where
        Self: 'a;
    type CustomIdent = String;

    fn get_core_container_style(&self, id: Id) -> &taffy::Style<String> {
        &self.nodes[usize::from(id)].style
    }

    fn resolve_calc_value(&self, handle: CalcHandle, basis: f32) -> f32 {
        let index = (handle.to_bits() / 8) as usize;
        let length = index
            .checked_sub(1)
            .and_then(|index| self.lengths.get(index));
        length.map_or(0.0, |length| length.at(basis))
    }

    fn set_unrounded_layout(&mut self, id: Id, layout: &Layout) {
        self.nodes[usize::from(id)].layout = *layout;
    }

    fn compute_child_layout(&mut self, id: Id, inputs: LayoutInput) -> LayoutOutput {
        self.compute(id.into(), inputs, None)
    }
}

impl LayoutContainingBlock for Tree<'_, '_> {
    type OofItemStyle<'a>
        = &'a taffy::Style<String>
    where
        Self: 'a;

    fn get_oof_item_style(&self, id: Id) -> &taffy::Style<String> {
        &self.nodes[usize::from(id)].style
    }

    fn clear_hoisted_children(&mut self, id: Id) {
        self.nodes[usize::from(id)].hoisted.clear();
    }

    fn add_hoisted_children(&mut self, id: Id, hoisted: &[Id]) {
        let own = &mut self.nodes[usize::from(id)].hoisted;
        own.extend(hoisted.iter().map(|id| usize::from(*id)));
    }

    fn get_detailed_layout_info(&self, id: Id) -> &DetailedLayoutInfo<String> {
        &self.nodes[usize::from(id)].details
    }
}

impl CacheTree for Tree<'_, '_> {
    fn cache_get(&self, id: Id, input: &LayoutInput) -> Option<LayoutOutput> {
        let cache = self.nodes[usize::from(id)].cache.as_ref()?;
        cache.get(input)
    }

    fn cache_store(&mut self, id: Id, input: &LayoutInput, output: LayoutOutput) {
        let cache = &mut self.nodes[usize::from(id)].cache;
        cache.get_or_insert_default().store(input, output);
    }

    fn cache_clear(&mut self, id: Id) {
        self.nodes[usize::from(id)].cache = None;
    }
}

impl LayoutBlockContainer for Tree<'_, '_> {
    type BlockContainerStyle<'a>
        = &'a taffy::Style<String>
    where
        Self: 'a;
    type BlockItemStyle<'a>
        = &'a taffy::Style<String>
    where
        Self: 'a;

    fn get_block_container_style(&self, id: Id) -> &taffy::Style<String> {
        self.get_core_container_style(id)
    }

    fn get_block_child_style(&self, id: Id) -> &taffy::Style<String> {
        self.get_core_container_style(id)
    }

    fn compute_block_child_layout(
        &mut self,
        id: Id,
        inputs: LayoutInput,
        context: Option<&mut BlockContext<'_>>,
    ) -> LayoutOutput {
        self.compute(id.into(), inputs, context)
    }
}

impl LayoutFlexboxContainer for Tree<'_, '_> {
    type FlexboxContainerStyle<'a>
        = &'a taffy::Style<String>
    where
        Self: 'a;
    type FlexboxItemStyle<'a>
        = &'a taffy::Style<String>
    where
        Self: 'a;

    fn get_flexbox_container_style(&self, id: Id) -> &taffy::Style<String> {
        self.get_core_container_style(id)
    }

    fn get_flexbox_child_style(&self, id: Id) -> &taffy::Style<String> {
        self.get_core_container_style(id)
    }
}

impl LayoutGridContainer for Tree<'_, '_> {
    type GridContainerStyle<'a>
        = &'a taffy::Style<String>
    where
        Self: 'a;
    type GridItemStyle<'a>
        = &'a taffy::Style<String>
    where
        Self: 'a;

    fn get_grid_container_style(&self, id: Id) -> &taffy::Style<String> {
        self.get_core_container_style(id)
    }

    fn get_grid_child_style(&self, id: Id) -> &taffy::Style<String> {
        self.get_core_container_style(id)
    }

    fn set_detailed_grid_info(&mut self, id: Id, info: taffy::DetailedGridInfo<String>) {
        self.nodes[usize::from(id)].details = DetailedLayoutInfo::Grid(Box::new(info));
    }
}

/// How far to the right anything goes in the boxes that count.
pub(crate) fn right_edge(
    boxes: &Boxes,
    nodes: &[Node],
    from: &mut dyn Iterator<Item = BoxId>,
    counts: &dyn Fn(BoxId) -> bool,
) -> f32 {
    let mut edge = 0.0_f32;
    let mut inside: Vec<_> = from.map(|id| (id, 0.0, f32::MAX)).collect();
    while let Some((id, x, mut most)) = inside.pop() {
        let own = &boxes.all[id];
        let node = &nodes[id];
        let x = x + node.layout.location.x;
        let is_on_page = counts(id);
        if is_on_page {
            edge = edge.max((x + node.layout.size.width).min(most));
        }
        if own.style.clips[0] {
            most = most.min(x + node.layout.size.width);
        }
        if let Kind::Inline(inline) = &own.kind {
            let lines = node.lines.iter().filter(|_| is_on_page);
            for own in lines.flat_map(|line| &line.placed) {
                edge = edge.max((x + own.x + own.width).min(most));
            }
            inside.extend(inline.pieces.iter().filter_map(|(_, piece)| match piece {
                crate::boxes::Piece::Box(id, _) | crate::boxes::Piece::Float(id) => {
                    Some((*id, x, most))
                }
                _ => None,
            }));
        }
        let mut children = &own.children[..];
        if let (Kind::Table(table), Some(grid)) = (&own.kind, &node.grid) {
            // Rows of long tables say how far they go from the edge of the table, so all do.
            let mut cells = table.cells.iter().map(|cell| cell.index);
            let rows = right_edge(boxes, nodes, &mut cells, counts);
            let rows = if is_on_page {
                rows.max(grid.edge)
            } else {
                rows
            };
            edge = edge.max((x + rows).min(most));
            children = &table.captions;
        }
        let inner = children
            .iter()
            .filter(|id| !boxes.all[**id].style.is_out_of_flow());
        inside.extend(inner.chain(&node.hoisted).map(|id| (*id, x, most)));
    }
    edge
}
