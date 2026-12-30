//! Exact D-SI numbers and unit expressions. No binary floating point is involved.
use crate::reading::{PREFIXES, UNITS};
use crate::{parse_decimal, Decimal, Error, Result};
use metrological_cbor::{Prefix, Unit as Named};
use std::fmt;
use std::str::FromStr;

/// A D-SI number preserves its lexical form as well as its exact numeric value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Number {
    text: String,
    finite: Option<Decimal>,
}

impl Number {
    /// Original token, including an explicit sign, trailing zeros and exponent.
    pub fn as_str(&self) -> &str {
        &self.text
    }
    /// Exact magnitude with sign. Special values have no finite representation.
    pub fn decimal(&self) -> Option<&Decimal> {
        self.finite.as_ref()
    }
    /// Distinguish an explicit minus sign on zero from unsigned zero.
    pub fn is_negative_zero(&self) -> bool {
        self.text.starts_with('-') && self.finite.as_ref().is_some_and(Decimal::is_zero)
    }
    /// A missing numeric value represented by the D-SI NaN token.
    pub fn is_nan(&self) -> bool {
        self.text == "NaN"
    }
    /// The special unlimited degrees-of-freedom token.
    pub fn is_infinite(&self) -> bool {
        self.text == "INF"
    }

    pub(super) fn field(token: &str, name: &str) -> Result<Self> {
        let name = name.strip_suffix("XMLList").unwrap_or(name);
        let dof = matches!(name, "degreesOfFreedom" | "effectiveDegreesOfFreedom");
        if dof && token == "INF" {
            return Ok(Self {
                text: token.into(),
                finite: None,
            });
        }
        let number = token.parse::<Self>()?;
        let Some(value) = number.decimal() else {
            return Ok(number);
        };
        let unsigned = token.strip_prefix('+').unwrap_or(token);
        let integer = unsigned.split('.').next().unwrap_or_default();
        if dof || name == "coverageFactor" {
            if !matches!(integer.as_bytes().first(), Some(b'1'..=b'9'))
                || token.contains(['E', 'e'])
            {
                return Err(Error::Invalid("coverage factor or degrees of freedom"));
            }
        } else if name == "coverageProbability" {
            if !matches!(integer, "0" | "1")
                || token.contains(['E', 'e'])
                || value.compare_quantity(&Decimal::from_int(1)?).is_gt()
            {
                return Err(Error::Invalid("coverage probability"));
            }
        } else if name == "valueCorrelation" {
            if value.compare_quantity(&Decimal::from_int(-1)?).is_lt()
                || value.compare_quantity(&Decimal::from_int(1)?).is_gt()
            {
                return Err(Error::Invalid("correlation coefficient"));
            }
        } else if matches!(
            name,
            "valueStandardMU" | "valueExpandedMU" | "standardUnc" | "uncertainty"
        ) && token.starts_with('-')
        {
            return Err(Error::Invalid("negative uncertainty magnitude"));
        }
        Ok(number)
    }
}

impl FromStr for Number {
    type Err = Error;
    fn from_str(token: &str) -> Result<Self> {
        if token.len() > 2048 {
            return Err(Error::Limit("numeric token"));
        }
        let finite = if token == "NaN" {
            None
        } else {
            Some(parse_decimal(token)?)
        };
        Ok(Self {
            text: token.into(),
            finite,
        })
    }
}

impl fmt::Display for Number {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

/// D-SI unit literal. Unknown unit names remain exchangeable without implying convertibility.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unit(String);

/// One named unit, its prefix and its integer power in a product.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Factor {
    /// Unit from the Metrological CBOR vocabulary.
    pub unit: Named,
    /// Optional SI prefix (None denotes no prefix).
    pub prefix: Prefix,
    /// Signed power of this factor.
    pub power: i32,
}

impl FromStr for Unit {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self> {
        if s.chars().any(|c| matches!(c, '\u{0}'..='\u{8}'|'\u{B}'|'\u{C}'|'\u{E}'..='\u{1F}'|'\u{FFFE}'|'\u{FFFF}')) {
            return Err(Error::Invalid("unit XML characters"));
        }
        if s.trim().is_empty() {
            return Err(Error::Invalid("empty unit"));
        }
        Ok(Self(s.into()))
    }
}

impl Unit {
    /// Convert between equally ordered unit products differing only in SI prefixes.
    /// The exponent of a unit power applies to its prefix as well.
    pub fn convert(&self, value: &Number, target: &Self) -> Result<Number> {
        let from = self.factors()?;
        let to = target.factors()?;
        if from.len() != to.len() {
            return Err(Error::Unsupported("different unit products"));
        }
        let mut shift = 0i64;
        for (a, b) in from.iter().zip(&to) {
            if a.unit != b.unit || a.power != b.power {
                return Err(Error::Unsupported("different unit factors"));
            }
            shift += (i64::from(a.prefix.exponent()) - i64::from(b.prefix.exponent()))
                * i64::from(a.power);
        }
        let number = value
            .decimal()
            .ok_or(Error::Invalid("non-finite conversion"))?;
        if shift == 0 {
            return Ok(value.clone());
        }
        if !(-10000..=10000).contains(&shift) {
            return Err(Error::Limit("unit exponent"));
        }
        let converted = number.rescale(shift as i32)?;
        let text = if value.is_negative_zero() {
            format!("-{converted}")
        } else {
            converted.to_string()
        };
        Ok(Number {
            text,
            finite: Some(converted),
        })
    }

    /// D-SI source spelling.
    pub fn as_str(&self) -> &str {
        &self.0
    }
    /// Decompose supported products, for example \kilo\metre\second\tothe{-2}.
    /// An opaque unit can be exchanged but has no inferred factors.
    pub fn factors(&self) -> Result<Vec<Factor>> {
        let mut tokens = self
            .0
            .strip_prefix('\\')
            .ok_or(Error::Unsupported("unit syntax"))?
            .split('\\')
            .peekable();
        let mut factors = Vec::new();
        while let Some(mut name) = tokens.next() {
            let mut prefix = Prefix::None;
            if let Some((_, p)) = PREFIXES.iter().find(|(s, _)| *s == name) {
                prefix = *p;
                name = tokens.next().ok_or(Error::Invalid("missing base unit"))?;
            }
            let unit = UNITS
                .iter()
                .find(|(s, _)| *s == name)
                .ok_or(Error::Unsupported("unit name"))?
                .1;
            let mut power = 1;
            if let Some(exp) = tokens
                .peek()
                .and_then(|s| s.strip_prefix("tothe{"))
                .and_then(|s| s.strip_suffix('}'))
            {
                power = exp.parse().map_err(|_| Error::Invalid("unit exponent"))?;
                tokens.next();
            }
            factors.push(Factor {
                unit,
                prefix,
                power,
            });
        }
        Ok(factors)
    }
}

impl fmt::Display for Unit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
