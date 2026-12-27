//! Columns of `columns`: they divide content as pages do.
//!
//! The columns of a box are one below the other in a part of the strip that no page has, so
//! that their content is divided as that of pages is. The painter moves each column to its
//! place on a page.

use std::rc::Rc;

use foliarch_core::{Error, Result};

use super::{PageInfo, Paginator, TOLERANCE};
use crate::boxes::BoxId;
use crate::css::style::{Size, Style};
use crate::sheets::PageForm;

/// Where the columns of the first box are in the strip, far below all pages.
const START: f64 = 1e9;
/// Distance between the columns of a box and those of the next one.
const REGION: f64 = 1e9;
/// Space above the columns of a box for what is moved up.
const ABOVE: f64 = 1e8;
/// Most steps in the search for the least height.
const MAX_STEPS: usize = 16;
/// Boxes with columns inside of others whose columns get the same height.
const MAX_BALANCED: usize = 2;

/// Number, width and distance of the columns of a box.
pub(crate) struct Shape {
    pub count: usize,
    pub width: f32,
    pub gap: f32,
}

impl Shape {
    pub fn new(style: &Style, width: f32) -> Self {
        /// More are too narrow for anything.
        const MOST: usize = 1000;
        let gap = style.gap[0].map_or(style.text.size, |gap| gap.at(width));
        let wanted = style.columns.width.map(|own| {
            let fit = (width + gap) / (own.max(1.0) + gap).max(1.0);
            // A tiny bit missing comes from the arithmetic.
            (fit + 0.001).floor().max(1.0) as usize
        });
        let count = match (wanted, style.columns.count) {
            (Some(wanted), Some(count)) => wanted.min(count),
            (wanted, count) => wanted.or(count).unwrap_or(1),
        };
        let count = count.clamp(1, MOST);
        let gaps = gap * (count - 1) as f32;
        Self {
            count,
            width: ((width - gaps) / count as f32).max(1.0),
            gap,
        }
    }
}

/// A column with content.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Column {
    /// Start and height in the part of the strip for columns.
    pub top: f64,
    pub height: f32,
    /// Place in the strip in which the box is.
    pub x: f32,
    pub y: f64,
    /// Height of the highest one beside it.
    pub row_height: f32,
    /// Whether it is the first one from the side at which text starts.
    pub is_first: bool,
}

/// Number of the box with columns that a place in the strip belongs to.
pub(crate) fn region(y: f64) -> Option<usize> {
    (y >= START).then(|| ((y - START) / REGION) as usize)
}

/// What is outside of the columns that are being filled.
pub(super) struct Flow {
    pages: Vec<PageInfo>,
    reserved: [f32; 2],
    solid: usize,
    around: Option<Box<Flow>>,
    form: Rc<PageForm>,
    /// Top of the first column.
    base: f64,
    /// Columns beside each other.
    count: usize,
    /// Height that the box around them has, if it does not grow.
    most: Option<f64>,
    /// The row in which that height ends, so that more columns are beside the others.
    open: Option<usize>,
    /// Tops of the rows of columns outside, and the room that each has.
    rows: Vec<[f64; 2]>,
    /// The page of the first row.
    page: usize,
    y: f64,
    /// More height than all of the content needs.
    enough: f64,
    /// The height of the columns in one of the rows.
    limit: Option<(usize, f64)>,
    pub content: BoxId,
    /// Whether something is divided that should not be, because it is higher than a column.
    pub is_cut: bool,
}

impl Flow {
    /// The first column on a page, from another one on, or just that one if no other page
    /// has any.
    pub fn next_page(&self, column: usize) -> usize {
        let next = column.next_multiple_of(self.count);
        let is_over = self.open.is_some_and(|open| next > open * self.count);
        if self.solid > 0 || is_over {
            column
        } else {
            next
        }
    }

    fn row(&self, column: usize) -> usize {
        (column / self.count).min(self.open.unwrap_or(usize::MAX))
    }

    pub fn base(&self) -> f64 {
        self.base
    }

    fn depth(&self) -> usize {
        1 + self.around.as_ref().map_or(0, |around| around.depth())
    }
}

impl Paginator<'_, '_, '_, '_> {
    /// Puts back what is outside of the current columns, or the columns again.
    fn swap(&mut self, flow: &mut Flow) {
        std::mem::swap(&mut self.paged.pages, &mut flow.pages);
        std::mem::swap(&mut self.reserved, &mut flow.reserved);
        std::mem::swap(&mut self.solid, &mut flow.solid);
        std::mem::swap(&mut self.flow, &mut flow.around);
    }

    /// Finds the place of another row of columns.
    fn add_row(&mut self, flow: &mut Flow) -> Result<()> {
        let mut own = match flow.rows.len() {
            _ if self.solid > 0 => [flow.y, flow.enough],
            0 => [flow.y, self.bottom(flow.page) - flow.y],
            index => {
                let top = self.next_top(flow.page + index - 1)?;
                [top, self.room(flow.page + index)]
            }
        };
        if let Some(most) = flow.most {
            let left = most - flow.rows.iter().map(|row| row[1]).sum::<f64>();
            if left <= own[1] + TOLERANCE {
                own[1] = left.max(1.0);
                flow.open = Some(flow.rows.len());
            }
        }
        flow.rows.push(own);
        Ok(())
    }

    pub(super) fn add_column(&mut self) -> Result<usize> {
        let index = self.paged.pages.len();
        let Some(mut flow) = self.flow.take() else {
            return Ok(index);
        };
        while flow.rows.len() <= flow.row(index) {
            self.swap(&mut flow);
            let result = self.add_row(&mut flow);
            self.swap(&mut flow);
            result?;
        }
        let row = flow.row(index);
        let mut height = flow.rows[row][1].min(flow.enough);
        if let Some((_, limit)) = flow.limit.filter(|(own, _)| *own == row) {
            height = height.min(limit);
        }
        let last = self.paged.pages.last();
        let top = last.map_or(flow.base, |last| last.top + f64::from(last.height));
        let is_over = row >= self.limits.max_pages || top - flow.base > REGION / 2.0;
        self.paged.pages.push(PageInfo {
            top,
            height: height.max(1.0) as f32,
            form: flow.form.clone(),
            is_used: false,
            is_blank: false,
            end: top,
        });
        self.flow = Some(flow);
        if is_over {
            return Err(Error::LimitExceeded {
                limit: "max_pages",
                max: self.limits.max_pages as u64,
            });
        }
        self.watch.check()?;
        Ok(index)
    }

    /// Remembers how far down content goes in its last column, or in all that it is in if it
    /// fills these.
    pub(super) fn reach(&mut self, y: f64, height: f32, fills: bool) -> Result<()> {
        let end = y + f64::from(height);
        let last = self.page_at((end - 2.0 * TOLERANCE).max(y))?;
        let first = if fills { self.page_at(y)? } else { last };
        for own in &mut self.paged.pages[first..=last] {
            let bottom = own.top + f64::from(own.height);
            own.end = own.end.max(end.min(bottom));
        }
        let own = &mut self.paged.pages[last];
        own.end = own.end.max(end);
        Ok(())
    }

    /// Gives content its places in columns, and returns the height of these.
    pub(super) fn columns(&mut self, id: BoxId, style: &Style, x: f32, y: f64) -> Result<f32> {
        let nodes = &self.trees[self.tree].nodes;
        let content = self.boxes.all[id].children[0];
        let width = nodes[id].layout.size.width;
        let shape = Shape::new(style, width);
        // Columns do not get higher than the box around them.
        let around = match style.border_box {
            true => {
                let padding = |side: usize| style.padding[side].fixed().unwrap_or(0.0);
                let borders = style.border_widths();
                padding(0) + padding(2) + borders[0] + borders[2]
            }
            false => 0.0,
        };
        let most = [style.height, style.max_height].into_iter();
        let most = most.filter_map(|own| match own {
            Size::Length(own) => own.fixed().map(|own| f64::from((own - around).max(1.0))),
            _ => None,
        });
        let most = most.min_by(f64::total_cmp);

        let next = self.regions.len();
        let region = *self.regions.entry(id).or_insert(next);
        let page = self.page_at(y)?;
        let enough = f64::from(nodes[content].layout.size.height) + 1000.0;
        let mut flow = Box::new(Flow {
            pages: Vec::new(),
            reserved: [0.0; 2],
            solid: 0,
            around: None,
            form: self.paged.pages[page].form.clone(),
            base: START + region as f64 * REGION + ABOVE,
            count: shape.count,
            most,
            open: None,
            rows: Vec::new(),
            page,
            y,
            enough,
            limit: None,
            content,
            is_cut: false,
        });
        self.swap(&mut flow);
        self.flow = Some(flow);
        let result = self.fill(content, &shape, !style.columns.fills_first);
        let Some(mut flow) = self.flow.take() else {
            return Ok(0.0);
        };
        self.swap(&mut flow);
        result?;

        let used = flow.pages.iter().rposition(|page| page.end > page.top);
        let pages = &flow.pages[..used.map_or(0, |last| last + 1)];
        let count = pages
            .len()
            .checked_sub(1)
            .map_or(0, |last| flow.row(last) + 1);
        let mut columns = Vec::with_capacity(pages.len());
        let mut end = y;
        for (index, outside) in flow.rows.iter().take(count).enumerate() {
            let first = index * shape.count;
            let row = match index + 1 == count {
                true => &pages[first..],
                false => &pages[first..first + shape.count],
            };
            let highest = row.iter().map(|page| page.end - page.top);
            let highest = highest.fold(0.0, f64::max);
            let [top, room] = match self.solid > 0 {
                true => [end, highest],
                false => *outside,
            };
            // Pages before the last one are full.
            let height = if index + 1 < count { room } else { highest };
            for (place, page) in row.iter().enumerate() {
                let across = place as f32 * (shape.width + shape.gap);
                columns.push(Column {
                    top: page.top,
                    height: page.height,
                    x: match style.text.rtl {
                        true => x + width - shape.width - across,
                        false => x + across,
                    },
                    y: top,
                    row_height: height as f32,
                    is_first: place == 0,
                });
            }
            end = top + height;
            if row.iter().any(|page| page.is_used) {
                self.mark_used(top, end)?;
            }
        }
        if self.paged.columns.len() <= region {
            self.paged.columns.resize_with(region + 1, Vec::new);
        }
        self.paged.columns[region] = columns;
        Ok((end - y) as f32)
    }

    /// Fills the columns one after the other, and then gives those of the last row the least
    /// height that is enough.
    fn fill(&mut self, content: BoxId, shape: &Shape, balances: bool) -> Result<()> {
        let done = self.done.clone();
        let repeats = self.paged.repeats.len();
        let run = |this: &mut Self, limit: Option<(usize, f64)>| {
            this.paged.pages.clear();
            this.paged.repeats.truncate(repeats);
            this.done.clone_from(&done);
            let base = this.flow.as_mut().map_or(0.0, |flow| {
                flow.limit = limit;
                flow.is_cut = false;
                flow.base
            });
            this.add_column()?;
            this.place(content, 0.0, base)?;
            let used = this.paged.pages.iter();
            let used = used.clone().rposition(|page| page.end > page.top);
            let is_cut = this.flow.as_ref().is_some_and(|flow| flow.is_cut);
            Ok::<_, Error>((used.map_or(0, |last| last + 1), is_cut))
        };
        let (count, was_cut) = run(self, None)?;
        let depth = self.flow.as_ref().map_or(0, |flow| flow.depth());
        if !balances || count == 0 || shape.count == 1 || depth > MAX_BALANCED {
            return Ok(());
        }
        let row = self.flow.as_ref().map_or(0, |flow| flow.row(count - 1));
        if count > (row + 1) * shape.count {
            return Ok(());
        }
        let heights = self.paged.pages[row * shape.count..count].iter();
        let heights = heights.map(|page| page.end - page.top);
        let (all, mut most) = heights.fold((0.0, 0.0), |(all, most), own: f64| {
            (all + own, own.max(most))
        });
        let mut least = all / shape.count as f64;
        let fits = |(count, is_cut): (usize, bool)| {
            count <= (row + 1) * shape.count && (was_cut || !is_cut)
        };
        let mut last = None;
        for _ in 0..MAX_STEPS {
            if most - least <= 1.0 {
                break;
            }
            let middle = (most + least) / 2.0;
            let is_enough = fits(run(self, Some((row, middle)))?);
            last = Some((middle, is_enough));
            match is_enough {
                true => {
                    // No column needs more than the highest one has.
                    let first = (row * shape.count).min(self.paged.pages.len());
                    let pages = self.paged.pages[first..].iter();
                    let highest = pages.map(|page| page.end - page.top);
                    most = highest.fold(0.0, f64::max).min(middle);
                }
                false => least = middle,
            }
        }
        if last.is_none_or(|(_, is_enough)| !is_enough) {
            run(self, Some((row, most + 0.01)))?;
        }
        Ok(())
    }
}
