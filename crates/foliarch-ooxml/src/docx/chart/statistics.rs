//! Bins of histograms and quartiles of box plots, as Excel calculates them.
//!
//! Microsoft publishes the formulas for bins in its help for histograms. How
//! numbers are rounded and compared, which that help does not say, follows from
//! the bins that Excel draws for the published data in the tests.

use foliarch_core::chart::{NumberRange, Spread};

/// Most bins, more than fit next to each other on a page.
const MAX_BINS: usize = 1000;

/// Values farther from a box than this many times its height are outliers.
const FAR: f64 = 1.5;

/// How values are divided into bins.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Binning {
    pub size: Size,
    /// Limits of additional bins for all lower and all higher values.
    pub underflow: Option<Limit>,
    pub overflow: Option<Limit>,
    /// Whether a value between two bins belongs to the higher one.
    pub left_closed: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) enum Size {
    #[default]
    Automatic,
    Width(f64),
    /// Number of bins, including those beyond the limits.
    Count(usize),
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Limit {
    Automatic,
    At(f64),
}

/// Counts finite values in bins.
pub(super) fn bins(values: &[f64], binning: &Binning) -> Vec<(NumberRange, usize)> {
    let count = values.len() as f64;
    let Some((low, high)) = ends(values) else {
        return Vec::new();
    };
    let mean = values.iter().map(|v| v / count).sum::<f64>();
    let squares = values.iter().map(|v| (v - mean).powi(2));
    let deviation = (squares.sum::<f64>() / (count - 1.0).max(1.0)).sqrt();
    let limit = |limit, sign: f64| match limit {
        Limit::Automatic => mean + sign * 3.0 * deviation,
        Limit::At(value) => value,
    };
    let left = binning.left_closed;
    // A bin that nothing is in is left out.
    let under = binning.underflow.map(|v| limit(v, -1.0));
    let under = under.filter(|v| if left { low < *v } else { low <= *v });
    let over = binning.overflow.map(|v| limit(v, 1.0));
    let over = over.filter(|v| if left { high >= *v } else { high > *v });
    let over = over.filter(|v| under.is_none_or(|under| under < *v));
    let (start, end) = (under.unwrap_or(low), over.unwrap_or(high));

    let outer = usize::from(under.is_some()) + usize::from(over.is_some());
    let (width, known) = match binning.size {
        Size::Automatic => (two_digits(3.5 * deviation / count.cbrt()), None),
        Size::Width(width) => (width, None),
        Size::Count(count) => {
            let count = count.saturating_sub(outer).clamp(1, MAX_BINS);
            ((end - start) / count as f64, Some(count))
        }
    };
    let is_divided = width > 0.0 && end > start;
    // Not a sum of widths, whose errors differ from those of Excel.
    let edge = |index: usize| start + index as f64 * width;
    let inner = match known {
        _ if !is_divided => usize::from(end >= start),
        Some(count) => count,
        None => {
            let mut count = (((end - start) / width) as usize).min(MAX_BINS);
            while count > 1 && edge(count - 1) >= end {
                count -= 1;
            }
            while edge(count) < end && count < MAX_BINS {
                count += 1;
            }
            count.max(1)
        }
    };
    // The last bin reaches the end even if there were too many.
    let upper = |index: usize| match index + 1 == inner {
        _ if !is_divided => end,
        true if known.is_some() || over.is_some() || edge(inner) < end => end,
        _ => edge(index + 1),
    };
    let mut out = Vec::new();
    if let Some(under) = under {
        out.push(NumberRange {
            ends: [None, Some(under)],
            closed: [false, !left],
        });
    }
    out.extend((0..inner).map(|index| {
        let is_first = index == 0 && under.is_none();
        let is_last = index + 1 == inner && over.is_none();
        NumberRange {
            ends: [Some(edge(index)), Some(upper(index))],
            closed: [left || is_first, !left || is_last],
        }
    }));
    if let Some(over) = over {
        out.push(NumberRange {
            ends: [Some(over), None],
            closed: [left, false],
        });
    }
    let mut counts = vec![0; out.len()];
    for value in values {
        // The first bin whose upper end is not below the value.
        let index = out.partition_point(|range| match range.ends[1] {
            Some(end) if range.closed[1] => end < *value,
            Some(end) => end <= *value,
            None => false,
        });
        if let Some(count) = counts.get_mut(index) {
            *count += 1;
        }
    }
    out.into_iter().zip(counts).collect()
}

/// Rounds to two digits.
fn two_digits(value: f64) -> f64 {
    format!("{value:.1e}").parse().unwrap_or(value)
}

fn ends(values: &[f64]) -> Option<(f64, f64)> {
    let low = values.iter().copied().reduce(f64::min)?;
    let high = values.iter().copied().reduce(f64::max)?;
    Some((low, high))
}

/// What a box shows of some values.
#[derive(Clone, Copy, Debug)]
pub(super) struct Shown {
    /// Whether quartiles are those of `QUARTILE.INC` instead of
    /// `QUARTILE.EXC`.
    pub inclusive: bool,
    pub outliers: bool,
    /// Whether the values that are not outliers are points, too.
    pub others: bool,
}

/// The distribution of finite values.
pub(super) fn spread(mut values: Vec<f64>, shown: Shown) -> Option<Spread> {
    values.sort_by(f64::total_cmp);
    let count = values.len() as f64;
    let last = values.len().checked_sub(1)?;
    let quartiles = [0.25, 0.5, 0.75].map(|part| {
        let position = match shown.inclusive {
            true => (count - 1.0) * part,
            false => (count + 1.0) * part - 1.0,
        };
        let position = position.clamp(0.0, last as f64);
        let index = position as usize;
        let (from, to) = (values[index], values[(index + 1).min(last)]);
        from + (to - from) * position.fract()
    });
    let [first, _, third] = quartiles;
    let reach = FAR * (third - first);
    let is_near = |value: &f64| (first - reach..=third + reach).contains(value);
    let near = || values.iter().copied().filter(is_near);
    Some(Spread {
        // Quartiles between two values can be beyond all that are near.
        low: near().next().unwrap_or(first).min(first),
        quartiles,
        high: near().next_back().unwrap_or(third).max(third),
        mean: values.iter().map(|v| v / count).sum(),
        points: values
            .iter()
            .filter(|value| match is_near(value) {
                true => shown.others,
                false => shown.outliers,
            })
            .copied()
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Data for which Excel 16.0.20527 drew the bins below, from
    /// <https://kire-kara.com/2026/11/06/excel-histogram-how-to/>.
    const LENGTHS: [f64; 50] = [
        25.01, 24.97, 25.03, 25.00, 24.95, 25.04, 25.02, 24.99, 25.06, 24.98, 25.01, 24.93, 25.03,
        25.00, 25.05, 24.96, 25.02, 24.99, 25.07, 25.01, 24.98, 25.04, 25.00, 24.94, 25.02, 25.11,
        24.97, 25.03, 25.01, 24.99, 25.05, 24.96, 25.00, 25.02, 24.98, 25.08, 25.01, 24.95, 25.03,
        25.00, 24.92, 25.04, 24.99, 25.02, 25.06, 24.97, 25.01, 25.03, 24.98, 25.00,
    ];

    fn counts(values: &[f64], binning: Binning) -> Vec<usize> {
        let bins = bins(values, &binning);
        bins.into_iter().map(|(_, count)| count).collect()
    }

    fn sized(size: Size) -> Binning {
        Binning {
            size,
            ..Default::default()
        }
    }

    #[test]
    fn bins_match_those_of_excel() {
        let automatic = bins(&LENGTHS, &Binning::default());
        assert_eq!(automatic[0].0.ends, [Some(24.92), Some(24.957)]);
        assert_eq!(
            counts(&LENGTHS, Binning::default()),
            [5, 13, 22, 7, 2, 1],
            "a width of 0.03676 is rounded to 0.037"
        );
        let wide = |width| counts(&LENGTHS, sized(Size::Width(width)));
        assert_eq!(wide(0.02), [3, 4, 7, 10, 11, 8, 4, 2, 0, 1]);
        assert_eq!(wide(0.01).len(), 19);
        assert_eq!(wide(0.1), [35, 15]);
        let seven = bins(&LENGTHS, &sized(Size::Count(7)));
        assert_eq!(seven.len(), 7);
        let [_, Some(end)] = seven[0].0.ends else {
            panic!("the first bin has no end");
        };
        assert!((end - 24.947_142_86).abs() < 1e-8);
        let numbers: Vec<f64> = (1..=50).map(f64::from).collect();
        let first = bins(&numbers, &Binning::default())[1].0;
        assert_eq!(
            (first.ends, first.closed),
            ([Some(15.0), Some(29.0)], [false, true])
        );
        // 24.9 + 2 * 0.1 is less than 25.1 in binary.
        let edges = [24.9, 25.0, 25.0, 25.0, 25.1, 25.1, 25.2];
        assert_eq!(counts(&edges, sized(Size::Width(0.1))), [4, 0, 3]);
    }

    #[test]
    fn values_beyond_the_limits_have_bins_of_their_own() {
        let binning = Binning {
            size: Size::Width(10.0),
            underflow: Some(Limit::At(30.0)),
            overflow: Some(Limit::At(55.0)),
            left_closed: false,
        };
        let values = [28.0, 30.0, 31.0, 40.0, 55.0, 56.0, 70.0];
        assert_eq!(counts(&values, binning), [2, 2, 0, 1, 2]);
        let left_closed = Binning {
            left_closed: true,
            ..binning
        };
        assert_eq!(counts(&values, left_closed), [1, 2, 1, 0, 3]);
        // Nothing is that low or that high.
        assert_eq!(counts(&[31.0, 40.0], binning), [2]);
        let four = Binning {
            size: Size::Count(4),
            ..binning
        };
        assert_eq!(counts(&values, four), [2, 2, 1, 2]);
    }

    #[test]
    fn extreme_values_give_a_bounded_number_of_bins() {
        let values = [-1e300, 0.0, 1e-300, 5e-324, 1.0, 1e300];
        let sizes = [
            Size::Automatic,
            Size::Width(5e-324),
            Size::Width(f64::MAX),
            Size::Width(-1.0),
            Size::Count(0),
            Size::Count(usize::MAX),
        ];
        for size in sizes {
            for limit in [None, Some(Limit::Automatic), Some(Limit::At(0.0))] {
                for values in [&values[..], &values[1..3], &values[4..5]] {
                    let binning = Binning {
                        size,
                        underflow: limit,
                        overflow: limit,
                        left_closed: size_is_automatic(size),
                    };
                    let counts = counts(values, binning);
                    assert!(counts.len() <= MAX_BINS + 2);
                    assert_eq!(counts.iter().sum::<usize>(), values.len(), "{binning:?}");
                }
            }
        }
    }

    fn size_is_automatic(size: Size) -> bool {
        matches!(size, Size::Automatic)
    }

    #[test]
    fn quartiles_are_those_of_the_functions_of_excel() {
        let shown = Shown {
            inclusive: false,
            outliers: true,
            others: false,
        };
        // Values, and results of `QUARTILE.INC` and `QUARTILE.EXC`, in
        // Microsoft's help for these functions.
        let values = vec![9.0, 10.0, 12.0, 1.0, 2.0, 4.0, 7.0, 8.0];
        let inclusive = Shown {
            inclusive: true,
            ..shown
        };
        let spread_of = |values: &[f64], shown| spread(values.to_vec(), shown).unwrap_or_default();
        assert_eq!(spread_of(&values, inclusive).quartiles[0], 3.5);
        assert_eq!(spread_of(&values, shown).quartiles, [2.5, 7.5, 9.75]);
        let values = [6., 7., 15., 36., 39., 40., 41., 42., 43., 47., 49.];
        assert_eq!(spread_of(&values, shown).quartiles, [15.0, 40.0, 43.0]);

        let far = [12., 14., 15., 16., 18., 19., 21., 22., 24., 26., 29., 40.];
        let near = spread_of(&far, inclusive);
        assert_eq!((near.low, near.high), (12.0, 29.0));
        assert_eq!(near.points, [40.0]);
        // The exclusive box is higher, and 40 is within 1.5 times its height.
        let all = spread_of(&far, shown);
        assert_eq!((all.high, all.points.len()), (40.0, 0));
        assert_eq!(spread_of(&[5.0], shown).quartiles, [5.0; 3]);
        assert_eq!(spread(Vec::new(), shown), None);
    }
}
