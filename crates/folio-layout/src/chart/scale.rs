//! Scales of axes with numbers.

/// Most intervals if the axis chooses them, and if the file sets them.
const MAX_AUTOMATIC: usize = 10;
const MAX_MANUAL: f64 = 500.0;

/// What a scale is made for.
#[derive(Clone, Debug, Default)]
pub(super) struct Request {
    /// Lowest and highest value of the data.
    pub range: Option<(f64, f64)>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub major: Option<f64>,
    pub minor: Option<f64>,
    /// Minor intervals in a major one, if they are given.
    pub minor_parts: Option<usize>,
    /// Base of a logarithmic scale.
    pub log: Option<f64>,
    pub reversed: bool,
    /// Whether the data are shares of 1.
    pub percent: bool,
    /// Whether to add space if a value is close to the border.
    pub spacious: bool,
    /// Whether the scale extends to or towards 0.
    pub to_zero: bool,
    /// Most intervals there is room for.
    pub intervals: usize,
}

/// Maps numbers to positions along an axis.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Scale {
    /// Limits; on a logarithmic scale, their logarithms.
    low: f64,
    high: f64,
    /// Distance of major ticks, and a value at which one is.
    step: f64,
    base: f64,
    /// Minor intervals in a major one.
    minor: usize,
    log: Option<f64>,
    reversed: bool,
}

impl Scale {
    pub fn new(request: &Request) -> Self {
        match request.log {
            Some(base) => Self::logarithmic(request, base),
            None => Self::linear(request),
        }
    }

    /// `calculateExplicitIncrementAndScaleForLinear` in
    /// `ScaleAutomatism.cxx`.
    fn linear(request: &Request) -> Self {
        let (low, high) = match request.range {
            Some((low, high)) if request.percent && low < 0.0 => {
                (-1.0, if high > 0.0 { 1.0 } else { 0.0 })
            }
            _ if request.percent => (0.0, 1.0),
            Some(range) => range,
            None => (0.0, 10.0),
        };
        let mut low = limited(request.min.unwrap_or(low));
        let mut high = limited(request.max.unwrap_or(high));
        let (mut auto_low, mut auto_high) = (request.min.is_none(), request.max.is_none());
        if low > high {
            if auto_high || !auto_low {
                high = low;
            } else {
                low = high;
            }
        }
        // Negative ranges are calculated like positive ones.
        let negated = low < 0.0 && high <= 0.0;
        if negated {
            (low, high) = (-high, -low);
            (auto_low, auto_high) = (auto_high, auto_low);
        }
        let (source_low, source_high) = (low, high);
        if auto_low && low > 0.0 && request.to_zero {
            low = match low == high || low / high < 5.0 / 6.0 {
                true => 0.0,
                false => low - (high - low) / 2.0,
            };
        }
        if low == high {
            if auto_high || !auto_low {
                high = if high == 0.0 { 1.0 } else { high * 2.0 };
            } else {
                low = if low == 0.0 { -1.0 } else { low / 2.0 };
            }
        }
        let base = match (auto_low, auto_high) {
            (false, _) => low,
            (true, false) => high,
            (true, true) => 0.0,
        };
        let mut automatic = request.major.is_none();
        let mut step = Step::for_size((high - low) / request.intervals.clamp(2, 10) as f64);
        let (mut from, mut to, mut distance) = (low, high, 1.0);
        for _ in 0..60 {
            distance = match request.major.filter(|_| !automatic) {
                Some(major) => major,
                None => step.size(),
            };
            let floor = |v: f64| base + floor((v - base) / distance) * distance;
            let ceil = |v: f64| base - floor_of_negated(v - base, distance);
            (from, to) = (low, high);
            let close = 20.0 / 21.0;
            if auto_low {
                from = floor(from);
                if request.spacious && from != 0.0 && (to - source_low) / (to - from) > close {
                    from -= distance;
                }
            }
            if auto_high {
                to = ceil(to);
                if request.spacious && to != 0.0 && (source_high - from) / (to - from) > close {
                    to += distance;
                }
            }
            let most = match automatic {
                true => request.intervals.clamp(2, MAX_AUTOMATIC) as f64,
                false => MAX_MANUAL,
            };
            if floor_count((to - from) / distance) <= most {
                break;
            }
            match automatic {
                true => step = step.next(),
                false => automatic = true,
            }
        }
        let base = if negated { -base } else { base };
        let (low, high) = if negated { (-to, -from) } else { (from, to) };
        let minor = match (request.major, request.minor) {
            _ if request.minor_parts.is_some() => request.minor_parts.unwrap_or_default(),
            (Some(major), Some(minor)) if !automatic && minor <= major => {
                (major / minor + 0.5) as usize
            }
            (_, Some(minor)) if minor <= distance => (distance / minor + 0.5) as usize,
            (_, Some(_)) => 2,
            _ => 5,
        };
        Self {
            low,
            high,
            step: distance,
            base,
            minor: minor.clamp(1, 100),
            log: None,
            reversed: request.reversed,
        }
        .checked()
    }

    /// `calculateExplicitIncrementAndScaleForLogarithmic`, on logarithms.
    fn logarithmic(request: &Request, base: f64) -> Self {
        let log = |v: f64| {
            let v = v.log(base);
            if v.is_finite() { v } else { 0.0 }
        };
        let (low, high) = match request.range {
            _ if request.percent => (0.0, 1.0),
            range => range.unwrap_or((1.0, base)),
        };
        let mut low = log(request.min.unwrap_or(low));
        let mut high = log(request.max.unwrap_or(high));
        let (auto_low, auto_high) = (request.min.is_none(), request.max.is_none());
        if low > high {
            high = low;
        }
        if auto_low {
            low = floor(low);
        }
        if auto_high {
            high = -floor(-high);
        }
        if low == high {
            if auto_low && high > 0.0 {
                low -= 1.0;
            } else {
                high += 1.0;
            }
        }
        let most = request.intervals.clamp(2, MAX_AUTOMATIC) as f64;
        let automatic = -floor(-(high - low) / most);
        let step = request.major.map_or(automatic, |v| log(v).max(automatic));
        let step = step.max(1.0);
        if auto_high {
            high = low - floor(-(high - low) / step) * step;
        }
        Self {
            low,
            high,
            step,
            base: low,
            minor: match request.minor_parts {
                Some(parts) => parts.clamp(1, 100),
                None if request.minor.is_some() => 9,
                None => 5,
            },
            log: Some(base),
            reversed: request.reversed,
        }
        .checked()
    }

    /// Replaces a scale that calculations with extreme values have spoiled.
    fn checked(self) -> Self {
        let sound = [self.low, self.high, self.step, self.base]
            .iter()
            .all(|v| v.is_finite())
            && self.high > self.low
            && self.step > 0.0
            && (self.high - self.low).is_finite();
        match sound {
            true => self,
            false => Self {
                low: 0.0,
                high: 1.0,
                step: 1.0,
                base: 0.0,
                minor: 1,
                ..self
            },
        }
    }

    /// Position of a value: 0 at the start of the axis and 1 at its end, or
    /// beyond them. `None` for values that a logarithmic scale lacks.
    pub fn position(&self, value: f64) -> Option<f64> {
        let value = match self.log {
            Some(base) if value > 0.0 => value.log(base),
            Some(_) => return None,
            None => value,
        };
        let part = (value - self.low) / (self.high - self.low);
        let part = if self.reversed { 1.0 - part } else { part };
        // Far beyond the ends, positions need not be exact.
        part.is_finite().then(|| part.clamp(-1000.0, 1000.0))
    }

    /// Like `position`, but on the axis.
    pub fn inside(&self, value: f64) -> f64 {
        let start = if self.reversed { 1.0 } else { 0.0 };
        self.position(value).unwrap_or(start).clamp(0.0, 1.0)
    }

    /// Lowest and highest value.
    pub fn limits(&self) -> (f64, f64) {
        (self.value(self.low), self.value(self.high))
    }

    /// Whether a part of the values from one to another is on the scale
    /// (`PlottingPositionHelper::clipYRange`).
    pub fn reaches(&self, from: f64, to: f64) -> bool {
        let (low, high) = self.limits();
        from.min(to) <= high && from.max(to) >= low
    }

    /// The value on the scale that is closest to zero, where bars start.
    pub fn origin(&self) -> f64 {
        let (low, high) = self.limits();
        let zero = if self.log.is_some() { 1.0 } else { 0.0 };
        f64::clamp(zero, low, high)
    }

    fn value(&self, position: f64) -> f64 {
        match self.log {
            Some(base) => base.powf(position),
            None => position,
        }
    }

    /// Values with major ticks.
    pub fn ticks(&self) -> Vec<f64> {
        self.marks(self.step)
            .map(|v| {
                // Sums of fractions are not exact; 0 must be.
                let v = if v.abs() < self.step * 1e-9 { 0.0 } else { v };
                self.value(v)
            })
            .collect()
    }

    /// Values with minor ticks.
    pub fn minor_ticks(&self) -> Vec<f64> {
        if let Some(base) = self.log {
            // Minor ticks have equal distances between powers.
            let count = self.minor;
            let ticks = self.marks(self.step).flat_map(|v| {
                let (from, to) = (base.powf(v), base.powf(v + self.step));
                (1..count).map(move |i| from + (to - from) * i as f64 / count as f64)
            });
            let (_, high) = self.limits();
            return ticks.filter(|v| v.is_finite() && *v <= high).collect();
        }
        self.marks(self.step / self.minor as f64).collect()
    }

    fn marks(&self, step: f64) -> impl Iterator<Item = f64> + use<> {
        let (low, high, base) = (self.low, self.high, self.base);
        let first = -floor(-(low - base) / step);
        let count = floor_count((high - (base + first * step)) / step) + 1.0;
        let count = count.clamp(0.0, MAX_MANUAL * 100.0) as usize;
        (0..count).map(move |i| base + (first + i as f64) * step)
    }
}

/// Keeps values far enough from the largest number to add and divide them.
fn limited(value: f64) -> f64 {
    match value.is_finite() {
        true => value.clamp(-1e300, 1e300),
        false => 0.0,
    }
}

/// Rounds down, but values just below a whole number up to it
/// (`rtl::math::approxFloor`).
fn floor(value: f64) -> f64 {
    let near = value.round();
    if (value - near).abs() <= near.abs().max(1.0) * 1e-9 {
        near
    } else {
        value.floor()
    }
}

fn floor_count(value: f64) -> f64 {
    if value.is_finite() {
        floor(value)
    } else {
        f64::MAX
    }
}

fn floor_of_negated(value: f64, distance: f64) -> f64 {
    floor(-value / distance) * distance
}

/// 1, 2 or 5 times a power of 10.
#[derive(Clone, Copy)]
struct Step {
    digit: f64,
    magnitude: f64,
}

impl Step {
    /// The next step from a size.
    fn for_size(size: f64) -> Self {
        if !size.is_finite() || size <= 1e-300 {
            return Self {
                digit: 1.0,
                magnitude: 1e-300,
            };
        }
        let magnitude = 10f64.powf(floor(size.log10()));
        let part = size / magnitude;
        let digit = [1.0, 2.0, 5.0]
            .into_iter()
            .find(|digit| part <= *digit * (1.0 + 1e-9));
        match digit {
            Some(digit) => Self { digit, magnitude },
            None => Self {
                digit: 1.0,
                magnitude: magnitude * 10.0,
            },
        }
    }

    fn next(self) -> Self {
        let (digit, magnitude) = match self.digit {
            1.0 => (2.0, self.magnitude),
            2.0 => (5.0, self.magnitude),
            _ => (1.0, self.magnitude * 10.0),
        };
        Self { digit, magnitude }
    }

    fn size(self) -> f64 {
        // Powers below 1 are exact only as the result of a division.
        let exponent = self.magnitude.log10().round() as i32;
        match exponent {
            -300..0 => self.digit / 10f64.powi(-exponent),
            _ => self.digit * self.magnitude,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(low: f64, high: f64) -> Request {
        Request {
            range: Some((low, high)),
            spacious: true,
            to_zero: true,
            intervals: 10,
            ..Default::default()
        }
    }

    #[test]
    fn automatic_scales_match_libreoffice() {
        let cases = [
            ((1.8, 5.0), (0.0, 6.0), 7),
            ((2.0, 4.3), (0.0, 5.0), 11),
            ((-3.0, 7.0), (-4.0, 8.0), 7),
            ((-9.0, -2.0), (-10.0, 0.0), 11),
            ((0.0, 0.0), (0.0, 1.0), 11),
        ];
        for ((low, high), limits, ticks) in cases {
            let scale = Scale::new(&request(low, high));
            assert_eq!(scale.limits(), limits, "{low} to {high}");
            assert_eq!(scale.ticks().len(), ticks, "{low} to {high}");
        }
    }

    #[test]
    fn fixed_limits_and_steps_are_kept() {
        let scale = Scale::new(&Request {
            min: Some(10.0),
            max: Some(25.0),
            major: Some(5.0),
            reversed: true,
            ..request(12.0, 20.0)
        });
        assert_eq!(scale.ticks(), [10.0, 15.0, 20.0, 25.0]);
        assert_eq!(scale.position(10.0), Some(1.0));
        assert_eq!(scale.position(25.0), Some(0.0));
    }

    #[test]
    fn logarithmic_scales_have_powers_as_ticks() {
        let scale = Scale::new(&Request {
            log: Some(10.0),
            ..request(3.0, 4000.0)
        });
        let ticks: Vec<_> = scale.ticks().iter().map(|v| v.round()).collect();
        assert_eq!(ticks, [1.0, 10.0, 100.0, 1000.0, 10_000.0]);
        assert_eq!(scale.position(100.0), Some(0.5));
        assert_eq!(scale.position(0.0), None);
    }

    #[test]
    fn extreme_values_give_a_bounded_scale() {
        let values = [
            0.0,
            5e-324,
            1e-310,
            1.0,
            1e300,
            f64::MAX,
            f64::MIN,
            f64::NAN,
            f64::INFINITY,
        ];
        for low in values {
            for high in values {
                for log in [None, Some(2.0), Some(1000.0)] {
                    for major in [None, Some(5e-324), Some(1e300)] {
                        let scale = Scale::new(&Request {
                            log,
                            major,
                            minor: major,
                            max: Some(high),
                            ..request(low, high)
                        });
                        assert!(scale.ticks().len() <= 502);
                        assert!(scale.minor_ticks().len() <= 50_100);
                        assert!((0.0..=1.0).contains(&scale.inside(low)));
                    }
                }
            }
        }
    }
}
