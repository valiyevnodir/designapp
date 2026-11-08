//! Measurements are stored as whole numbers of 1/1000 PDF point.
//! 72 points = 1 inch. Display units (mm, inch, pt) never change stored data.

/// A length stored as a whole number of 1/1000 point (no rounding drift).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize)]
pub struct Length(i64);

impl Length {
    pub const UNITS_PER_POINT: i64 = 1000;
    const POINTS_PER_INCH: f64 = 72.0;
    const MM_PER_INCH: f64 = 25.4;

    pub const fn from_units(units: i64) -> Self {
        Length(units)
    }

    pub const fn units(self) -> i64 {
        self.0
    }

    pub fn from_pt(pt: f64) -> Self {
        Length((pt * Self::UNITS_PER_POINT as f64).round() as i64)
    }

    pub fn to_pt(self) -> f64 {
        self.0 as f64 / Self::UNITS_PER_POINT as f64
    }

    pub fn from_inch(inch: f64) -> Self {
        Self::from_pt(inch * Self::POINTS_PER_INCH)
    }

    pub fn to_inch(self) -> f64 {
        self.to_pt() / Self::POINTS_PER_INCH
    }

    pub fn from_mm(mm: f64) -> Self {
        Self::from_inch(mm / Self::MM_PER_INCH)
    }

    pub fn to_mm(self) -> f64 {
        self.to_inch() * Self::MM_PER_INCH
    }
}

impl std::ops::Add for Length {
    type Output = Length;
    fn add(self, other: Length) -> Length {
        Length(self.0 + other.0)
    }
}

impl std::ops::Sub for Length {
    type Output = Length;
    fn sub(self, other: Length) -> Length {
        Length(self.0 - other.0)
    }
}

impl std::ops::Neg for Length {
    type Output = Length;
    fn neg(self) -> Length {
        Length(-self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_inch_is_72000_units() {
        assert_eq!(Length::from_inch(1.0).units(), 72_000);
    }

    #[test]
    fn points_round_trip_exactly() {
        assert_eq!(Length::from_pt(595.276).units(), 595_276);
        assert_eq!(Length::from_units(595_276).to_pt(), 595.276);
    }

    #[test]
    fn a4_width_in_mm() {
        let w = Length::from_mm(210.0);
        assert_eq!(w.units(), 595_276);
        assert!((w.to_mm() - 210.0).abs() < 0.001);
    }

    #[test]
    fn stored_value_never_drifts() {
        let original = Length::from_mm(123.456);
        let again = Length::from_units(original.units());
        assert_eq!(original, again);
    }

    #[test]
    fn adding_and_subtracting_is_exact() {
        let a = Length::from_mm(10.0);
        let b = Length::from_mm(0.1);
        assert_eq!((a + b) - b, a);
        assert_eq!(-(-a), a);
    }
}
