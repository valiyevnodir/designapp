//! Reading lengths the user types into a field: a number in the document's unit
//! (mm unless the document uses another), or with a unit
//! (`12pt`, `1in`, `2cm`, `3mm`), and simple sums: `20+5`, `100/3`, `2*15`,
//! `(10+5)*2`, `1in-2mm`. A comma works as the decimal mark too (`12,5`).
//! The result is rounded once, at the end, to the nearest length unit
//! (1/360,000 mm), so `100/3` is 33.3333 mm to within 1/720,000 mm.

use document::units::{Density, Length, Unit};
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputError {
    Empty,
    /// Something that is not a number, unit, operator or bracket.
    Unexpected(String),
    UnknownUnit(String),
    DivideByZero,
    /// For example `5mm * 2mm` (an area) or `2 / 5mm`.
    NotALength,
}

impl fmt::Display for InputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InputError::Empty => write!(f, "Please type a value."),
            InputError::Unexpected(t) => write!(f, "\"{t}\" is not understood here."),
            InputError::UnknownUnit(u) => {
                write!(f, "\"{u}\" is not a known unit (use mm, cm, pt or in).")
            }
            InputError::DivideByZero => write!(f, "Cannot divide by zero."),
            InputError::NotALength => write!(f, "The result is not a length."),
        }
    }
}

/// A value while calculating: a length (in mm) or a plain number.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Value {
    Mm(f64),
    Number(f64),
}

/// Read a typed length. Plain numbers are in `unit`; a typed "px" counts
/// at the px unit's density, else at 72 per inch (use `parse_length_at` in a
/// document, whose density applies).
pub fn parse_length(text: &str, unit: Unit) -> Result<Length, InputError> {
    let density = match unit {
        Unit::Px(d) => d,
        _ => Density::SCREEN,
    };
    parse_length_at(text, unit, density)
}

/// Read a typed length in a document: plain numbers are in `unit`, a typed
/// "px" is a pixel at `density` (the document's).
pub fn parse_length_at(text: &str, unit: Unit, density: Density) -> Result<Length, InputError> {
    let mut p = Parser {
        chars: text.trim().chars().collect(),
        pos: 0,
        unit_mm: unit.of(Length::from_units(Length::UNITS_PER_MM)).recip(),
        px_mm: Unit::Px(density).of(Length::from_units(Length::UNITS_PER_MM)).recip(),
    };
    if p.chars.is_empty() {
        return Err(InputError::Empty);
    }
    let value = p.sum()?;
    p.skip_spaces();
    if p.pos < p.chars.len() {
        return Err(InputError::Unexpected(p.rest()));
    }
    let mm = p.mm(value);
    if !mm.is_finite() {
        return Err(InputError::NotALength);
    }
    Ok(Length::from_mm(mm))
}

/// Read a typed plain number (sums allowed, like `300*2`), without a unit.
pub fn parse_number(text: &str) -> Option<f64> {
    let mut p = Parser { chars: text.trim().chars().collect(), pos: 0, unit_mm: 1.0, px_mm: 25.4 / 72.0 };
    if p.chars.is_empty() {
        return None;
    }
    let value = p.sum().ok()?;
    p.skip_spaces();
    match value {
        Value::Number(n) if p.pos == p.chars.len() && n.is_finite() => Some(n),
        _ => None,
    }
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
    /// How many mm one plain number is (the document's unit).
    unit_mm: f64,
    /// How many mm one typed "px" is (the document's density).
    px_mm: f64,
}

impl Parser {
    /// A value in mm; a plain number counts in the document's unit.
    fn mm(&self, v: Value) -> f64 {
        match v {
            Value::Mm(v) => v,
            Value::Number(n) => n * self.unit_mm,
        }
    }

    fn skip_spaces(&mut self) {
        while self.chars.get(self.pos).is_some_and(|c| c.is_whitespace()) {
            self.pos += 1;
        }
    }

    fn peek(&mut self) -> Option<char> {
        self.skip_spaces();
        self.chars.get(self.pos).copied()
    }

    fn rest(&self) -> String {
        self.chars[self.pos..].iter().collect()
    }

    /// sum = product (('+' | '-') product)*
    fn sum(&mut self) -> Result<Value, InputError> {
        let mut left = self.product()?;
        while let Some(op @ ('+' | '-')) = self.peek() {
            self.pos += 1;
            let right = self.product()?;
            // A sum is a length unless both sides are plain numbers.
            left = match (left, right) {
                (Value::Number(a), Value::Number(b)) => {
                    Value::Number(if op == '+' { a + b } else { a - b })
                }
                _ => {
                    let (a, b) = (self.mm(left), self.mm(right));
                    Value::Mm(if op == '+' { a + b } else { a - b })
                }
            };
        }
        Ok(left)
    }

    /// product = factor (('*' | '/') factor)*
    fn product(&mut self) -> Result<Value, InputError> {
        let mut left = self.factor()?;
        while let Some(op @ ('*' | '/' | '×' | '÷')) = self.peek() {
            self.pos += 1;
            let right = self.factor()?;
            left = match (op, left, right) {
                ('*' | '×', Value::Mm(a), Value::Number(b))
                | ('*' | '×', Value::Number(a), Value::Mm(b)) => Value::Mm(a * b),
                ('*' | '×', Value::Number(a), Value::Number(b)) => Value::Number(a * b),
                ('*' | '×', Value::Mm(_), Value::Mm(_)) => return Err(InputError::NotALength),
                (_, _, Value::Mm(r) | Value::Number(r)) if r == 0.0 => {
                    return Err(InputError::DivideByZero)
                }
                (_, Value::Mm(a), Value::Number(b)) => Value::Mm(a / b),
                (_, Value::Number(a), Value::Number(b)) => Value::Number(a / b),
                (_, Value::Mm(a), Value::Mm(b)) => Value::Number(a / b),
                (_, Value::Number(_), Value::Mm(_)) => return Err(InputError::NotALength),
            };
        }
        Ok(left)
    }

    /// factor = '-' factor | '(' sum ')' | number unit?
    fn factor(&mut self) -> Result<Value, InputError> {
        match self.peek() {
            Some('-') => {
                self.pos += 1;
                Ok(match self.factor()? {
                    Value::Mm(v) => Value::Mm(-v),
                    Value::Number(v) => Value::Number(-v),
                })
            }
            Some('(') => {
                self.pos += 1;
                let v = self.sum()?;
                if self.peek() != Some(')') {
                    return Err(InputError::Unexpected(self.rest()));
                }
                self.pos += 1;
                Ok(v)
            }
            Some(c) if c.is_ascii_digit() || c == '.' || c == ',' => self.number(),
            Some(_) => Err(InputError::Unexpected(self.rest())),
            None => Err(InputError::Unexpected(String::new())),
        }
    }

    fn number(&mut self) -> Result<Value, InputError> {
        let start = self.pos;
        while self
            .chars
            .get(self.pos)
            .is_some_and(|c| c.is_ascii_digit() || *c == '.' || *c == ',')
        {
            self.pos += 1;
        }
        let digits: String = self.chars[start..self.pos]
            .iter()
            .map(|c| if *c == ',' { '.' } else { *c })
            .collect();
        let n: f64 = digits
            .parse()
            .map_err(|_| InputError::Unexpected(digits.clone()))?;
        // A space may come between the number and its unit ("3 mm").
        let after_number = self.pos;
        self.skip_spaces();
        if !self.chars.get(self.pos).is_some_and(|c| c.is_alphabetic()) {
            self.pos = after_number;
        }
        let unit_start = self.pos;
        while self.chars.get(self.pos).is_some_and(|c| c.is_alphabetic()) {
            self.pos += 1;
        }
        let unit: String = self.chars[unit_start..self.pos].iter().collect();
        let mm_per = match unit.to_lowercase().as_str() {
            "" => return Ok(Value::Number(n)),
            "mm" => 1.0,
            "cm" => 10.0,
            "pt" => 25.4 / 72.0,
            "px" => self.px_mm,
            "in" => 25.4,
            other => return Err(InputError::UnknownUnit(other.to_string())),
        };
        Ok(Value::Mm(n * mm_per))
    }
}

/// Read a typed color: `#285AC8`, `285ac8`, or the short forms `8` (#888888),
/// `8a` (#8A8A8A) and `#f80` (#FF8800).
pub fn parse_hex_color(text: &str) -> Option<document::model::Color> {
    let hex = text.trim().trim_start_matches('#');
    let digits: Vec<u8> = hex
        .chars()
        .map(|c| c.to_digit(16).map(|d| d as u8))
        .collect::<Option<_>>()?;
    let (r, g, b) = match digits.as_slice() {
        // One digit repeats six times (8 -> 888888), two repeat three times
        // (8a -> 8a8a8a), three are each doubled (f80 -> ff8800).
        [d] => (d * 17, d * 17, d * 17),
        [h, l] => (h * 16 + l, h * 16 + l, h * 16 + l),
        [r, g, b] => (r * 17, g * 17, b * 17),
        [r1, r2, g1, g2, b1, b2] => (r1 * 16 + r2, g1 * 16 + g2, b1 * 16 + b2),
        _ => return None,
    };
    Some(document::model::Color { r, g, b })
}

/// A color as `#RRGGBB`.
pub fn hex_of(c: document::model::Color) -> String {
    format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mm(v: f64) -> Length {
        Length::from_mm(v)
    }

    fn mm_in(text: &str) -> Result<Length, InputError> {
        parse_length(text, Unit::Mm)
    }

    #[test]
    fn plain_numbers_follow_the_document_unit() {
        assert_eq!(parse_length("2", Unit::In), Ok(mm(50.8)));
        assert_eq!(parse_length("2+1mm", Unit::In), Ok(mm(51.8)));
        assert_eq!(parse_length("72", Unit::Pt), Ok(mm(25.4)));
        assert_eq!(parse_length("72", Unit::Px(Density::SCREEN)), Ok(mm(25.4)));
        assert_eq!(parse_length_at("300px", Unit::Mm, Density::PRINT), Ok(mm(25.4)));
        let screen = Density::new(1920, mm(3000.0)).unwrap();
        assert_eq!(parse_length("1920", Unit::Px(screen)), Ok(mm(3000.0)));
        assert_eq!(parse_length("1in+72px", Unit::Mm), Ok(mm(50.8)));
        assert_eq!(parse_length("1.5", Unit::Cm), Ok(mm(15.0)));
        assert_eq!(parse_length("10/2", Unit::Cm), Ok(mm(50.0)));
    }

    #[test]
    fn plain_numbers_are_millimetres() {
        assert_eq!(mm_in("20"), Ok(mm(20.0)));
        assert_eq!(mm_in(" 12.5 "), Ok(mm(12.5)));
        assert_eq!(mm_in("12,5"), Ok(mm(12.5)));
        assert_eq!(mm_in("-3"), Ok(mm(-3.0)));
    }

    #[test]
    fn units_are_converted_exactly() {
        assert_eq!(mm_in("12pt"), Ok(Length::from_pt(12.0)));
        assert_eq!(mm_in("1in"), Ok(mm(25.4)));
        assert_eq!(mm_in("2cm"), Ok(mm(20.0)));
        assert_eq!(mm_in("3 mm"), Ok(mm(3.0)));
        assert_eq!(mm_in("1IN"), Ok(mm(25.4)));
    }

    #[test]
    fn sums_work() {
        assert_eq!(mm_in("20+5"), Ok(mm(25.0)));
        assert_eq!(mm_in("2*15"), Ok(mm(30.0)));
        assert_eq!(mm_in("(10+5)*2"), Ok(mm(30.0)));
        assert_eq!(mm_in("1in-2mm"), Ok(mm(23.4)));
        assert_eq!(mm_in("10 - 2 - 3"), Ok(mm(5.0)), "left to right");
        assert_eq!(mm_in("100/3"), Ok(Length::from_units(12_000_000)));
        assert_eq!(mm_in("297/2"), Ok(mm(148.5)));
    }

    #[test]
    fn mistakes_are_explained() {
        assert_eq!(mm_in(""), Err(InputError::Empty));
        assert_eq!(mm_in("5ft"), Err(InputError::UnknownUnit("ft".into())));
        assert_eq!(mm_in("5/0"), Err(InputError::DivideByZero));
        assert_eq!(mm_in("5mm*2mm"), Err(InputError::NotALength));
        assert!(matches!(mm_in("5+"), Err(InputError::Unexpected(_))));
        assert!(matches!(mm_in("abc"), Err(InputError::Unexpected(_))));
    }

    #[test]
    fn hex_colors() {
        use document::model::Color;
        let blue = Color { r: 0x28, g: 0x5A, b: 0xC8 };
        assert_eq!(parse_hex_color("#285AC8"), Some(blue));
        assert_eq!(parse_hex_color(" 285ac8 "), Some(blue));
        assert_eq!(parse_hex_color("#f80"), Some(Color { r: 255, g: 136, b: 0 }));
        assert_eq!(parse_hex_color("8"), Some(Color { r: 0x88, g: 0x88, b: 0x88 }));
        assert_eq!(parse_hex_color("8a"), Some(Color { r: 0x8A, g: 0x8A, b: 0x8A }));
        assert_eq!(parse_hex_color("#12345"), None);
        assert_eq!(parse_hex_color("blue"), None);
        assert_eq!(hex_of(blue), "#285AC8");
    }
}
