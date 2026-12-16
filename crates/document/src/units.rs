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

/// How many pixels fit into a length: `pixels` per `per` (an exact ratio,
/// kept in lowest terms). 300 ppi = 300 per inch; a screen 1920 px wide and
/// 3 m long = 1920 per 3000 mm, so the page is exactly 1920 px whatever the
/// ppi works out to (Step 20).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct Density {
    pub pixels: i64,
    pub per: Length,
}

fn gcd(a: i64, b: i64) -> i64 {
    let (mut a, mut b) = (a.abs(), b.abs());
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a.max(1)
}

/// `num / den` (both above 0) as the closest fraction whose top and bottom
/// are at most `limit`: the exact one in lowest terms when it fits, else the
/// best approximation (continued fractions). None when not above 0.
pub fn closest_fraction(num: i128, den: i128, limit: i128) -> Option<(i64, i64)> {
    if num <= 0 || den <= 0 || limit < 1 {
        return None;
    }
    let (mut a, mut b) = (num, den);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    let (num, den) = (num / a, den / a);
    if num <= limit && den <= limit {
        return Some((i64::try_from(num).ok()?, i64::try_from(den).ok()?));
    }
    // Convergents h/k of the continued fraction of num/den.
    let (mut h0, mut k0, mut h1, mut k1) = (0i128, 1i128, 1i128, 0i128);
    let (mut n, mut d) = (num, den);
    while d != 0 {
        let q = n / d;
        let (h2, k2) = (q * h1 + h0, q * k1 + k0);
        if h2 > limit || k2 > limit {
            // The best semiconvergent that still fits, if closer.
            let t = ((limit - h0) / h1.max(1)).min((limit - k0) / k1.max(1)).min(q);
            let (hs, ks) = (t * h1 + h0, t * k1 + k0);
            let off = |h: i128, k: i128| (h as f64 / k as f64 - num as f64 / den as f64).abs();
            let (h, k) = if t > 0 && ks > 0 && off(hs, ks) < off(h1, k1) { (hs, ks) } else { (h1, k1) };
            if h <= 0 || k <= 0 {
                return None;
            }
            return Some((h as i64, k as i64));
        }
        (h0, k0, h1, k1) = (h1, k1, h2, k2);
        (n, d) = (d, n - q * d);
    }
    Some((h1 as i64, k1 as i64))
}

impl Density {
    /// The most a density's two numbers may be (so that sums with them
    /// never overflow): a density that would need more is approximated
    /// (far below a millionth of a pixel over the largest page).
    pub const LIMIT: i128 = 1_000_000_000_000;

    /// `pixels / per` length units, kept within `LIMIT`.
    pub fn from_fraction(pixels: i128, per: i128) -> Option<Density> {
        let (p, l) = closest_fraction(pixels, per, Density::LIMIT)?;
        Density::new(p, Length::from_units(l))
    }

    /// 72 per inch (1 px = 1 pt): px documents start with it.
    pub const SCREEN: Density = Density { pixels: 1, per: Length::from_units(Length::UNITS_PER_POINT) };
    /// 300 per inch: other documents start with it.
    pub const PRINT: Density = Density { pixels: 1, per: Length::from_units(30_480) };

    /// `pixels` over `per`, in lowest terms (None when either is not above 0).
    pub fn new(pixels: i64, per: Length) -> Option<Density> {
        if pixels <= 0 || per.units() <= 0 {
            return None;
        }
        let g = gcd(pixels, per.units());
        Some(Density { pixels: pixels / g, per: Length::from_units(per.units() / g) })
    }

    /// From pixels per inch (up to 3 decimals are kept exactly).
    pub fn from_ppi(ppi: f64) -> Option<Density> {
        if !ppi.is_finite() || ppi <= 0.0 {
            return None;
        }
        Density::new((ppi * 1000.0).round() as i64, Length::from_units(1000 * Length::UNITS_PER_INCH))
    }

    pub fn ppi(self) -> f64 {
        self.pixels as f64 * Length::UNITS_PER_INCH as f64 / self.per.units() as f64
    }

    /// A length in pixels.
    pub fn pixels_in(self, l: Length) -> f64 {
        (l.units() as i128 * self.pixels as i128) as f64 / self.per.units() as f64
    }

    /// A number of pixels as a length (nearest length unit).
    pub fn length_of(self, px: f64) -> Length {
        Length::from_units((px * self.per.units() as f64 / self.pixels as f64).round() as i64)
    }

    /// One pixel as an exact step.
    pub fn pixel(self) -> Step {
        Step { num: self.per.units(), den: self.pixels }
    }
}

/// A grid size: `num / den` length units (exact, so a grid of pixels at any
/// density never drifts: the 1000th pixel is where it belongs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    num: i64,
    den: i64,
}

impl From<Length> for Step {
    fn from(l: Length) -> Step {
        Step { num: l.units(), den: 1 }
    }
}

impl Step {
    /// The nearest point of the grid (to the nearest length unit).
    pub fn round(self, l: Length) -> Length {
        let num = self.num.max(1) as i128;
        let den = self.den.max(1) as i128;
        let n = div_round(l.units() as i128 * den, num);
        Length::from_units(div_round(n * num, den) as i64)
    }

    /// The step as a length (nearest length unit).
    pub fn length(self) -> Length {
        Length::from_units(div_round(self.num as i128, self.den.max(1) as i128) as i64)
    }

    /// `k` steps as a length (exact up to the nearest length unit).
    pub fn times(self, k: i64) -> Length {
        Length::from_units(div_round(self.num as i128 * k as i128, self.den.max(1) as i128) as i64)
    }
}

/// a / b rounded to the nearest whole number (halves upward), b > 0.
fn div_round(a: i128, b: i128) -> i128 {
    (a * 2 + b).div_euclid(b * 2)
}

/// A unit the user can choose to see and type lengths in. Display only:
/// stored values never change when the unit changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Unit {
    #[default]
    Mm,
    Cm,
    Pt,
    In,
    /// Pixels at the document's density (`Document::unit` fills it in; the
    /// saved data names only the unit, the density is saved on its own).
    Px(Density),
}

impl serde::Serialize for Unit {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(match self {
            Unit::Mm => "Mm",
            Unit::Cm => "Cm",
            Unit::Pt => "Pt",
            Unit::In => "In",
            Unit::Px(_) => "Px",
        })
    }
}

impl<'de> serde::Deserialize<'de> for Unit {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Unit, D::Error> {
        let name = String::deserialize(d)?;
        Ok(match name.as_str() {
            "Mm" => Unit::Mm,
            "Cm" => Unit::Cm,
            "Pt" => Unit::Pt,
            "In" => Unit::In,
            "Px" => Unit::Px(Density::SCREEN),
            other => return Err(serde::de::Error::unknown_variant(other, &["Mm", "Cm", "Pt", "In", "Px"])),
        })
    }
}

impl Unit {
    pub const ALL: [Unit; 5] = [Unit::Mm, Unit::Cm, Unit::Pt, Unit::In, Unit::Px(Density::SCREEN)];

    pub fn name(self) -> &'static str {
        match self {
            Unit::Mm => "mm",
            Unit::Cm => "cm",
            Unit::Pt => "pt",
            Unit::In => "in",
            Unit::Px(_) => "px",
        }
    }

    /// The same unit, whatever the pixel density.
    pub fn same_kind(self, other: Unit) -> bool {
        std::mem::discriminant(&self) == std::mem::discriminant(&other)
    }

    pub fn is_px(self) -> bool {
        matches!(self, Unit::Px(_))
    }

    /// One of this unit as an exact step.
    fn one(self) -> Step {
        match self {
            Unit::Mm => Step::from(Length::from_units(Length::UNITS_PER_MM)),
            Unit::Cm => Step::from(Length::from_units(10 * Length::UNITS_PER_MM)),
            Unit::Pt => Step::from(Length::from_units(Length::UNITS_PER_POINT)),
            Unit::In => Step::from(Length::from_units(Length::UNITS_PER_INCH)),
            Unit::Px(d) => d.pixel(),
        }
    }

    /// What dragging and drawing round to: 1 mm (also for cm), 1 pt, 1/16 in, 1 px.
    pub fn step(self) -> Step {
        match self {
            Unit::Mm | Unit::Cm => Step::from(Length::from_units(Length::UNITS_PER_MM)),
            Unit::In => Step::from(Length::from_units(Length::UNITS_PER_INCH / 16)),
            other => other.one(),
        }
    }

    /// What a plain arrow key moves, as an exact step (also the grid new
    /// pictures and pasted text land on).
    pub fn nudge(self) -> Step {
        match self {
            Unit::Mm | Unit::Cm => Step::from(Length::from_units(Length::UNITS_PER_MM)),
            Unit::In => Step::from(Length::from_units(Length::UNITS_PER_INCH / 10)),
            other => other.one(),
        }
    }

    /// What the arrow keys move: (with Ctrl, plain, with Shift). Always 1/10,
    /// 1 and 10 of a step: 0.1 / 1 / 10 mm (also for cm), 0.1 / 1 / 10 pt,
    /// 0.01 / 0.1 / 1 in, 0.1 / 1 / 10 px.
    pub fn nudges(self) -> (Length, Length, Length) {
        let base = self.nudge();
        (
            Step { num: base.num, den: base.den * 10 }.length(),
            base.length(),
            base.times(10),
        )
    }

    /// A length in this unit as a number.
    pub fn of(self, l: Length) -> f64 {
        match self {
            Unit::Px(d) => d.pixels_in(l),
            other => {
                let s = other.one();
                l.units() as f64 * s.den as f64 / s.num as f64
            }
        }
    }

    /// A number in this unit as a length (nearest length unit).
    pub fn length(self, v: f64) -> Length {
        match self {
            Unit::Px(d) => d.length_of(v),
            other => Length::from_units((v * other.one().num as f64).round() as i64),
        }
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
                assert_eq!(Unit::In.nudges().0, Length::from_inch(0.01));
        assert_eq!(Unit::Pt.nudges().2, Length::from_pt(10.0));
        assert_eq!(Unit::Mm.nudges().0, Length::from_mm(0.1));
        let px = Unit::Px(Density::SCREEN);
        assert_eq!(px.format(Length::from_inch(1.0)), "72");
        assert_eq!(px.step().length(), Length::from_pt(1.0));
    }

    #[test]
    fn pixels_at_any_density_land_exactly() {
        // A street screen: 1920 px over 3 m (about 16.256 ppi).
        let d = Density::new(1920, Length::from_mm(3000.0)).unwrap();
        let px = Unit::Px(d);
        assert_eq!(px.of(Length::from_mm(3000.0)), 1920.0);
        assert_eq!(px.length(1920.0), Length::from_mm(3000.0));
        // The 1000th pixel of the grid is exactly 1000 px from 0.
        let near = px.length(1000.0) + Length::from_mm(0.3);
        assert_eq!(px.format(px.step().round(near)), "1000");
        assert_eq!(Density::from_ppi(300.0), Some(Density::PRINT));
        assert_eq!(Density::from_ppi(72.0), Some(Density::SCREEN));
        assert!((d.ppi() - 16.256).abs() < 1e-9);
        assert_eq!(Unit::In.step().length(), Length::from_units(571_500));
    }
}
