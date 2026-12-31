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

/// Takes the lines of the header and of the footer out of the others. They are at the edge of
/// the page and apart from its text, and a third of what is close together is in one of some
/// areas.
pub fn take_margins(
    lines: &mut Vec<TextLine>,
    page: &Frame,
    areas: &[Frame],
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
    let is_marked = |frame: &Frame| {
        let is_inside = |area: &Frame| area.common(frame) > INSIDE * frame.area();
        areas.iter().any(is_inside)
    };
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
        let marked = block.iter().filter(|index| is_marked(&frames[**index]));
        let own = place(&frames[first]);
        let is_apart = block.iter().all(|index| place(&frames[*index]) == own);
        if is_apart && marked.count() * 3 >= block.len() {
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

#[cfg(test)]
mod tests {
    use foliarch_core::scan::TextWord;

    use super::*;

    /// The lines of a page of 1000 by 1000 that are its header, its text and its footer, by
    /// their numbers. Each is 20 high and given by its left edge, its middle and its length.
    fn parts(lines: &[[f32; 3]], areas: &[[f32; 4]]) -> [Vec<String>; 3] {
        let line = |(index, [x, y, length]): (usize, &[f32; 3])| TextLine {
            start: [*x, *y],
            length: *length,
            height: 20.0,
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
        let areas: Vec<_> = areas.iter().copied().map(frame).collect();
        let [header, footer] = take_margins(&mut lines, &page, &areas, &straight);
        let names = |lines: Vec<TextLine>| {
            let words = lines.into_iter().flat_map(|line| line.words);
            words.map(|word| word.text).collect()
        };
        [names(header), names(lines), names(footer)]
    }

    #[test]
    fn headers_and_footers_are_at_the_edges_of_a_page_with_text() {
        let lines = [
            [100.0, 50.0, 300.0],
            [100.0, 120.0, 800.0],
            [100.0, 500.0, 800.0],
            [480.0, 960.0, 40.0],
        ];
        // The second area is only a part of its line, and the third in the middle of the page.
        let areas = [
            [90.0, 35.0, 410.0, 65.0],
            [100.0, 105.0, 300.0, 135.0],
            [90.0, 485.0, 910.0, 515.0],
            [470.0, 945.0, 530.0, 975.0],
        ];
        let [header, text, footer] = parts(&lines, &areas);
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
            [100.0, 50.0, 300.0],
            [100.0, 74.0, 300.0],
            [100.0, 98.0, 300.0],
        ];
        let [header, text, _] = parts(&[&block[..], &lines[2..]].concat(), &areas[..1]);
        assert_eq!((header.len(), text.len()), (3, 2));
        let long: Vec<_> = (0..6)
            .map(|at| [100.0, 50.0 + 24.0 * at as f32, 300.0])
            .collect();
        let [header, text, _] = parts(&long, &[[90.0, 0.0, 410.0, 140.0]]);
        assert_eq!((header.len(), text.len()), (0, 6));
        // The picture of a single line is no page.
        let [header, text, footer] = parts(&lines[..1], &areas);
        assert_eq!((header.len(), text.len(), footer.len()), (0, 1, 0));
    }
}
