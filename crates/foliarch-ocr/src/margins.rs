//! Finds the header and footer of a page.

use foliarch_core::scan::TextLine;

use crate::frame::{Frame, Straight, X, Y};
use crate::order::frames;

/// Share of the page above and below in which headers and footers can be.
const MARGIN: f32 = 0.15;
/// Share of a line that must be in the area of a header or footer.
const INSIDE: f32 = 0.5;
/// Gap to other lines that parts them, in heights of a line.
const GAP: f32 = 0.6;
/// How much surer it may be that lines are text of the page.
const DOUBT: f32 = 0.25;
/// The same for lines that are large or many words, as headlines and captions are.
const DOUBT_OF_TEXT: f32 = 0.1;
/// Height of large lines, in heights of the text.
const LARGE: f32 = 1.5;
/// Words from which lines that are close together are many.
const MANY_WORDS: usize = 16;

/// Takes the lines of the header and of the footer out of the others. They are at the edge of
/// the page and apart from its text, a third of what is close together is in one of the first
/// areas, and it is not much surer that they are in the second ones, which are text.
pub fn take_margins(
    lines: &mut Vec<TextLine>,
    page: &Frame,
    [margins, texts]: &[Vec<(f32, Frame)>; 2],
    straight: &Straight,
) -> [Vec<TextLine>; 2] {
    let margin = MARGIN * page.height();
    let frames = frames(lines, straight);
    // Whether a line is above or below the text, by where its middle is.
    let place = |frame: &Frame| {
        let middle = (frame.low[Y] + frame.high[Y]) / 2.0;
        if middle < page.low[Y] + margin {
            Some(0)
        } else if middle > page.high[Y] - margin {
            Some(1)
        } else {
            None
        }
    };
    // How sure it is that a line is in one of some areas.
    let sure = |areas: &[(f32, Frame)], frame: &Frame| {
        let around = areas
            .iter()
            .filter(|(_, area)| area.common(frame) > INSIDE * frame.area());
        around.map(|(sure, _)| *sure).fold(0.0, f32::max)
    };
    let usual = usual_height(&frames);
    let is_close = |own: &Frame, other: &Frame| {
        let gap = (own.low[Y] - other.high[Y]).max(other.low[Y] - own.high[Y]);
        let height = own.height().min(other.height());
        own.overlap(other, X) > 0.0
            && (-0.5..GAP).contains(&(gap / height))
            && own.height().max(other.height()) < 1.5 * height
    };
    let mut places = vec![None; lines.len()];
    let mut left: Vec<_> = (0..lines.len()).collect();
    while let Some(first) = left.pop() {
        let mut block = vec![first];
        let mut at = 0;
        while let Some(own) = block.get(at).map(|index| &frames[*index]) {
            block.extend(left.extract_if(.., |other| is_close(own, &frames[*other])));
            at += 1;
        }
        let own = place(&frames[first]);
        let is_apart = block.iter().all(|index| place(&frames[*index]) == own);
        let marked = block
            .iter()
            .filter(|index| sure(margins, &frames[**index]) > 0.0);
        let mean = |of: &dyn Fn(&Frame) -> f32| {
            let sum: f32 = block.iter().map(|index| of(&frames[*index])).sum();
            sum / block.len() as f32
        };
        let doubt = mean(&|frame| sure(texts, frame) - sure(margins, frame));
        let words: usize = block.iter().map(|index| lines[*index].words.len()).sum();
        let most = if words >= MANY_WORDS || mean(&Frame::height) > LARGE * usual {
            DOUBT_OF_TEXT
        } else {
            DOUBT
        };
        if is_apart && marked.count() * 3 >= block.len() && doubt <= most {
            block.iter().for_each(|index| places[*index] = own);
        }
    }
    let mut out = [Vec::new(), Vec::new()];
    // A picture of nothing but such lines is no page.
    if places.iter().all(Option::is_some) {
        return out;
    }
    let mut rest = Vec::new();
    for (line, place) in std::mem::take(lines).into_iter().zip(places) {
        match place {
            Some(place) => out[place].push(line),
            None => rest.push(line),
        }
    }
    *lines = rest;
    out
}

/// The height that half of the text does not exceed, by its length.
fn usual_height(frames: &[Frame]) -> f32 {
    let mut sizes: Vec<_> = frames.iter().map(|f| (f.height(), f.width())).collect();
    sizes.sort_by(|a, b| a.0.total_cmp(&b.0));
    let half = sizes.iter().map(|(_, width)| width).sum::<f32>() / 2.0;
    let mut sum = 0.0;
    let middle = sizes.iter().find(|(_, width)| {
        sum += width;
        sum >= half
    });
    middle.map_or(0.0, |(height, _)| *height)
}

#[cfg(test)]
mod tests {
    use foliarch_core::scan::TextWord;

    use super::*;

    /// The lines of a page of 1000 by 1000 that are its header, its text and its footer, by
    /// their numbers. Each is given by its left edge, its middle, its length and its height. It is
    /// 0.3 sure that the areas are headers or footers.
    fn parts(
        lines: &[[f32; 4]],
        areas: &[[f32; 4]],
        texts: &[(f32, [f32; 4])],
    ) -> [Vec<String>; 3] {
        let line = |(index, [x, y, length, height]): (usize, &[f32; 4])| TextLine {
            start: [*x, *y],
            length: *length,
            height: *height,
            angle: 0.0,
            words: vec![TextWord {
                text: index.to_string(),
                span: [0.0, *length],
                confidence: 1.0,
            }],
            confidence: 1.0,
            gap: Default::default(),
        };
        let frame = |[left, top, right, bottom]: [f32; 4]| Frame {
            low: [left, top],
            high: [right, bottom],
        };
        let mut lines: Vec<_> = lines.iter().enumerate().map(line).collect();
        let straight = Straight::new(&lines);
        let page = frame([0.0, 0.0, 1000.0, 1000.0]);
        let areas = areas.iter().map(|area| (0.3, frame(*area))).collect();
        let texts = texts
            .iter()
            .map(|(sure, area)| (*sure, frame(*area)))
            .collect();
        let [header, footer] = take_margins(&mut lines, &page, &[areas, texts], &straight);
        let names = |lines: Vec<TextLine>| {
            let words = lines.into_iter().flat_map(|line| line.words);
            words.map(|word| word.text).collect()
        };
        [names(header), names(lines), names(footer)]
    }

    #[test]
    fn headers_and_footers_are_at_the_edges_of_a_page_with_text() {
        let lines = [
            [100.0, 50.0, 300.0, 20.0],
            [100.0, 120.0, 800.0, 20.0],
            [100.0, 500.0, 800.0, 20.0],
            [480.0, 960.0, 40.0, 20.0],
        ];
        // The second area is only a part of its line, and the third in the middle of the page.
        let areas = [
            [90.0, 35.0, 410.0, 65.0],
            [100.0, 105.0, 300.0, 135.0],
            [90.0, 485.0, 910.0, 515.0],
            [470.0, 945.0, 530.0, 975.0],
        ];
        let [header, text, footer] = parts(&lines, &areas, &[]);
        assert_eq!(
            (header, text, footer),
            (
                vec!["0".into()],
                vec!["1".into(), "2".into()],
                vec!["3".into()]
            )
        );
        // The whole block counts, and none of it if it goes on in the text.
        let block = [
            [100.0, 50.0, 300.0, 20.0],
            [100.0, 74.0, 300.0, 20.0],
            [100.0, 98.0, 300.0, 20.0],
        ];
        let [header, text, _] = parts(&[&block[..], &lines[2..]].concat(), &areas[..1], &[]);
        assert_eq!((header.len(), text.len()), (3, 2));
        let long: Vec<_> = (0..6)
            .map(|at| [100.0, 50.0 + 24.0 * at as f32, 300.0, 20.0])
            .collect();
        let [header, text, _] = parts(&long, &[[90.0, 0.0, 410.0, 140.0]], &[]);
        assert_eq!((header.len(), text.len()), (0, 6));
        // The picture of a single line is no page.
        let [header, text, footer] = parts(&lines[..1], &areas, &[]);
        assert_eq!((header.len(), text.len(), footer.len()), (0, 1, 0));
    }

    #[test]
    fn headlines_and_captions_are_no_headers() {
        let area = [90.0, 20.0, 410.0, 80.0];
        let headers = |height, sure| {
            let lines = [[100.0, 50.0, 300.0, height], [100.0, 500.0, 800.0, 20.0]];
            parts(&lines, &[area], &[(sure, area)])[0].len()
        };
        // The network may be a little surer that a small line is text, but not much.
        assert_eq!([headers(20.0, 0.5), headers(20.0, 0.6)], [1, 0]);
        // Of a large one it has to be about as sure.
        assert_eq!([headers(40.0, 0.35), headers(40.0, 0.5)], [1, 0]);
    }
}
