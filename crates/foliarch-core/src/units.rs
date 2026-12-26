use std::iter::Sum;
use std::ops::{Add, AddAssign, Neg, Sub, SubAssign};

/// A length in twentieths of a point (1/1440 inch).
///
/// Word stores most lengths in twips and LibreOffice Writer lays text out in
/// whole twips, so using the same integer unit reproduces its rounding.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Twips(pub i32);

impl Twips {
    /// Zero length.
    pub const ZERO: Self = Self(0);

    /// Converts English Metric Units (914 400 per inch), rounding to nearest.
    /// Values outside the representable range saturate.
    pub fn from_emu(emu: i64) -> Self {
        let half = if emu < 0 { -317 } else { 317 };
        let twips = emu.saturating_add(half) / 635;
        Self(twips.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32)
    }

    /// Converts points, rounding to nearest.
    pub fn from_points(points: f32) -> Self {
        Self((points * 20.0).round() as i32)
    }

    /// This length in points.
    pub fn to_points(self) -> f32 {
        self.0 as f32 / 20.0
    }
}

impl Add for Twips {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        Self(self.0.saturating_add(rhs.0))
    }
}

impl Sub for Twips {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self {
        Self(self.0.saturating_sub(rhs.0))
    }
}

impl Neg for Twips {
    type Output = Self;
    fn neg(self) -> Self {
        Self(self.0.saturating_neg())
    }
}

impl AddAssign for Twips {
    fn add_assign(&mut self, rhs: Self) {
        *self = *self + rhs;
    }
}

impl SubAssign for Twips {
    fn sub_assign(&mut self, rhs: Self) {
        *self = *self - rhs;
    }
}

impl Sum for Twips {
    fn sum<I: Iterator<Item = Self>>(iter: I) -> Self {
        iter.fold(Self::ZERO, Add::add)
    }
}

#[cfg(test)]
mod tests {
    use super::Twips;

    #[test]
    fn emu_conversion_rounds_and_saturates() {
        assert_eq!(Twips::from_emu(914_400), Twips(1440));
        assert_eq!(Twips::from_emu(317), Twips(0));
        assert_eq!(Twips::from_emu(318), Twips(1));
        assert_eq!(Twips::from_emu(-318), Twips(-1));
        assert_eq!(Twips::from_emu(i64::MAX), Twips(i32::MAX));
    }
}
