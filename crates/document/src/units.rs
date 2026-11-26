//! Measurements are stored as whole numbers of 1/360,000 millimetre.
//! On this scale a millimetre (360,000), a point (127,000) and an inch (9,144,000)
//! are all whole numbers, because 1 inch = 25.4 mm = 72 points exactly. So any
//! value typed in mm (up to 4 decimals), points or inches (up to 3 decimals) is
//! stored exactly, and adding or subtracting never drifts.
//! Display units are a UI matter and never change stored data.

/// The name of the unit, written into the saved data so the numbers explain themselves.
pub const LENGTH_UNIT: &str = "1/360000 mm";

/// A length stored as a whole number of 1/360,000 mm.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, serde::Serialize, serde::Deserialize)]
pub struct Length(i64);

impl Length {
    pub const UNITS_PER_MM: i64 = 360_000;
    pub const UNITS_PER_POINT: i64 = 127_000;
    pub const UNITS_PER_INCH: i64 = 9_144_000;

    pub const ZERO: Length = Length(0);

    /// For leaving zero values out of the saved data.
    pub fn is_zero(&self) -> bool {
        self.0 == 0
    }

    pub const fn from_units(units: i64) -> Self {
        Length(units)
    }

    pub const fn units(self) -> i64 {
        self.0
    }

    /// The nearest mark on the scale (exact for up to 4 decimals of a mm).
    pub fn from_mm(mm: f64) -> Self {
        Length((mm * Self::UNITS_PER_MM as f64).round() as i64)
    }

    pub fn to_mm(self) -> f64 {
        self.0 as f64 / Self::UNITS_PER_MM as f64
    }

    /// The nearest mark on the scale (exact for up to 3 decimals of a point).
    pub fn from_pt(pt: f64) -> Self {
        Length((pt * Self::UNITS_PER_POINT as f64).round() as i64)
    }

    pub fn to_pt(self) -> f64 {
        self.0 as f64 / Self::UNITS_PER_POINT as f64
    }

    /// The nearest mark on the scale (exact for up to 3 decimals of an inch).
    pub fn from_inch(inch: f64) -> Self {
        Length((inch * Self::UNITS_PER_INCH as f64).round() as i64)
    }

    pub fn to_inch(self) -> f64 {
        self.0 as f64 / Self::UNITS_PER_INCH as f64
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
    fn mm_point_and_inch_are_whole_numbers_of_units() {
        assert_eq!(Length::from_mm(25.4), Length::from_inch(1.0));
        assert_eq!(Length::from_pt(72.0), Length::from_inch(1.0));
        assert_eq!(Length::from_inch(1.0).units(), 9_144_000);
    }

    #[test]
    fn a4_is_exact() {
        assert_eq!(Length::from_mm(210.0).units(), 75_600_000);
        assert_eq!(Length::from_mm(297.0).units(), 106_920_000);
        assert_eq!(Length::from_mm(210.0).to_mm(), 210.0);
    }

    #[test]
    fn small_typed_values_are_exact() {
        assert_eq!(Length::from_mm(0.0001).units(), 36);
        assert_eq!(Length::from_pt(0.001).units(), 127);
        assert_eq!(Length::from_inch(0.001).units(), 9_144);
        assert_eq!(Length::from_mm(123.4567).units(), 44_444_412);
    }

    #[test]
    fn repeated_moves_never_drift() {
        let step = Length::from_mm(1.0);
        let mut x = Length::from_mm(20.0);
        for _ in 0..100 {
            x = x + step;
        }
        assert_eq!(x, Length::from_mm(120.0));

        let step = Length::from_mm(0.1);
        let mut y = Length::from_mm(0.0);
        for _ in 0..1000 {
            y = y + step;
        }
        assert_eq!(y, Length::from_mm(100.0));
    }

    #[test]
    fn adding_and_subtracting_is_exact() {
        let a = Length::from_mm(10.0);
        let b = Length::from_pt(0.5);
        assert_eq!((a + b) - b, a);
        assert_eq!(-(-a), a);
    }
}

/// A unit the user can choose to see and type lengths in. Display only:
/// stored values never change when the unit changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Unit {
    #[default]
    Mm,
    Cm,
    Pt,
    In,
    /// Pixels: 72 per inch for now (so 1 px = 1 pt in size); a DPI setting
    /// comes later. A unit of its own, listed separately.
    Px,
}

/// Pixels per inch until the DPI setting exists.
pub const PIXELS_PER_INCH: i64 = 72;

impl Unit {
    pub const ALL: [Unit; 5] = [Unit::Mm, Unit::Cm, Unit::Pt, Unit::In, Unit::Px];

    pub fn name(self) -> &'static str {
        match self {
            Unit::Mm => "mm",
            Unit::Cm => "cm",
            Unit::Pt => "pt",
            Unit::In => "in",
            Unit::Px => "px",
        }
    }

    /// How many length units one of this unit is (all whole numbers).
    pub fn units(self) -> i64 {
        match self {
            Unit::Mm => Length::UNITS_PER_MM,
            Unit::Cm => 10 * Length::UNITS_PER_MM,
            Unit::Pt => Length::UNITS_PER_POINT,
            Unit::In => Length::UNITS_PER_INCH,
            Unit::Px => Length::UNITS_PER_INCH / PIXELS_PER_INCH,
        }
    }

    /// What dragging and drawing round to: 1 mm (also for cm), 1 pt, 1/16 in.
    pub fn step(self) -> Length {
        Length::from_units(match self {
            Unit::Mm | Unit::Cm => Length::UNITS_PER_MM,
            Unit::Pt => Length::UNITS_PER_POINT,
            Unit::In => Length::UNITS_PER_INCH / 16,
            Unit::Px => Length::UNITS_PER_INCH / PIXELS_PER_INCH,
        })
    }

    /// What the arrow keys move: (with Ctrl, plain, with Shift). Always 1/10,
    /// 1 and 10 of a step: 0.1 / 1 / 10 mm (also for cm), 0.1 / 1 / 10 pt,
    /// 0.01 / 0.1 / 1 in.
    pub fn nudges(self) -> (Length, Length, Length) {
        let base = match self {
            Unit::Mm | Unit::Cm => Length::UNITS_PER_MM,
            Unit::Pt => Length::UNITS_PER_POINT,
            Unit::In => Length::UNITS_PER_INCH / 10,
            Unit::Px => Length::UNITS_PER_INCH / PIXELS_PER_INCH,
        };
        (
            Length::from_units(base / 10),
            Length::from_units(base),
            Length::from_units(base * 10),
        )
    }

    /// A length in this unit as a number.
    pub fn of(self, l: Length) -> f64 {
        l.units() as f64 / self.units() as f64
    }

    /// A number in this unit as a length (nearest length unit).
    pub fn length(self, v: f64) -> Length {
        Length::from_units((v * self.units() as f64).round() as i64)
    }

    /// For showing: up to 4 decimals (5 for cm, so 0.0001 mm still shows),
    /// trailing zeros dropped.
    pub fn format(self, l: Length) -> String {
        let decimals = if self == Unit::Cm { 5 } else { 4 };
        let text = format!("{:.*}", decimals, self.of(l));
        let text = text.trim_end_matches('0').trim_end_matches('.');
        if text == "-0" { "0".to_string() } else { text.to_string() }
    }
}

#[cfg(test)]
mod unit_tests {
    use super::*;

    #[test]
    fn units_convert_and_show() {
        assert_eq!(Unit::In.length(1.0), Length::from_mm(25.4));
        assert_eq!(Unit::Pt.format(Length::from_mm(25.4)), "72");
        assert_eq!(Unit::Cm.format(Length::from_mm(12.5)), "1.25");
        assert_eq!(Unit::Mm.format(Length::from_mm(-0.00001)), "0");
        assert_eq!(Unit::In.step(), Length::from_units(571_500));
        assert_eq!(Unit::In.nudges().0, Length::from_inch(0.01));
        assert_eq!(Unit::Pt.nudges().2, Length::from_pt(10.0));
        assert_eq!(Unit::Mm.nudges().0, Length::from_mm(0.1));
        assert_eq!(Unit::Px.format(Length::from_inch(1.0)), "72");
        assert_eq!(Unit::Px.step(), Length::from_pt(1.0));
    }
}
