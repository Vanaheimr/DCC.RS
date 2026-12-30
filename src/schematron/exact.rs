//! Exact scientific decimals with a separate exponent. Comparing very distant
//! orders never expands an untrusted exponent into a string of zeroes.
use crate::{reading::PREFIXES, Error, Result};
use num_bigint::{BigInt, Sign};
use num_traits::{Signed, ToPrimitive, Zero};
use std::cmp::Ordering;

#[derive(Clone)]
pub(super) struct Exact {
    pub n: BigInt,
    pub exp: BigInt,
}
impl Exact {
    pub fn parse(token: &str) -> Result<Option<Self>> {
        let token = token.trim_matches([' ', '\n', '\r', '\t']);
        if token.len() > 4096 {
            return Err(Error::Limit("numeric token length"));
        }
        let (body, power) = token.split_once(['E', 'e']).unwrap_or((token, "0"));
        let unsigned = body.strip_prefix(['+', '-']).unwrap_or(body);
        let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
        if whole.is_empty() && fraction.is_empty()
            || !whole
                .bytes()
                .chain(fraction.bytes())
                .all(|b| b.is_ascii_digit())
            || !power
                .trim_start_matches(['+', '-'])
                .bytes()
                .all(|b| b.is_ascii_digit())
        {
            return Ok(None);
        }
        let Ok(exp) = power.parse::<BigInt>() else {
            return Ok(None);
        };
        let Ok(n) = body.replace('.', "").parse::<BigInt>() else {
            return Ok(None);
        };
        Ok(Some(Self {
            n,
            exp: exp - fraction.len(),
        }))
    }
    pub fn product(&self, other: &Self) -> Self {
        Self {
            n: &self.n * &other.n,
            exp: &self.exp + &other.exp,
        }
    }
    pub fn compare(&self, other: &Self) -> Ordering {
        if self.n.sign() != other.n.sign() || self.n.is_zero() {
            return self.n.cmp(&other.n);
        }
        let x = self.n.abs().to_string();
        let y = other.n.abs().to_string();
        let width = x.len().max(y.len());
        let order = (&self.exp + x.len())
            .cmp(&(&other.exp + y.len()))
            .then_with(|| {
                x.bytes()
                    .chain(std::iter::repeat(b'0'))
                    .take(width)
                    .cmp(y.bytes().chain(std::iter::repeat(b'0')).take(width))
            });
        if self.n.sign() == Sign::Minus {
            order.reverse()
        } else {
            order
        }
    }
}

pub(super) struct Cell {
    pub value: Option<Exact>,
    pub unit: Option<String>,
}
fn coordinate(unit: &str) -> Option<&str> {
    if unit == r"\one" {
        return Some("");
    }
    let coordinate = unit.strip_suffix(r"\tothe{2}")?;
    let name = coordinate.strip_prefix('\\')?;
    let base = if let Some((p, u)) = name.split_once('\\') {
        if !PREFIXES.iter().any(|(s, _)| *s == p) {
            return None;
        }
        u
    } else {
        name
    };
    (!base.is_empty() && base.bytes().all(|b| b.is_ascii_alphabetic())).then_some(coordinate)
}
fn compatible(a: &str, b: &str, c: &str) -> bool {
    if a == b && b == c && !a.is_empty() {
        return true;
    }
    let (Some(x), Some(y)) = (coordinate(a), coordinate(b)) else {
        return false;
    };
    !c.is_empty() && (c.strip_prefix(x) == Some(y) || c.strip_prefix(y) == Some(x))
}

// Congruence scaling removes the absolute decimal order of each diagonal.
// Only the remaining exponent spread matters to the integer elimination.
pub(super) fn psd(columns: &[Vec<Cell>]) -> Option<bool> {
    let shifts = columns
        .iter()
        .enumerate()
        .map(|(i, col)| {
            let x = col[i].value.as_ref()?;
            Some(if x.n.is_zero() {
                BigInt::zero()
            } else {
                (&x.exp + x.n.abs().to_string().len()) / 2
            })
        })
        .collect::<Option<Vec<BigInt>>>()?;
    let mut values = Vec::new();
    for (i, col) in columns.iter().enumerate() {
        for (j, cell) in col.iter().enumerate() {
            if !compatible(
                col[i].unit.as_deref()?,
                columns[j][j].unit.as_deref()?,
                cell.unit.as_deref()?,
            ) {
                return None;
            }
            let x = cell.value.as_ref()?;
            if i > j && !x.compare(columns[j][i].value.as_ref()?).is_eq() {
                return Some(false);
            }
            let digits = x.n.to_string();
            let trimmed = digits.trim_end_matches('0');
            let zeros = digits.len() - trimmed.len();
            values.push((
                if x.n.is_zero() {
                    BigInt::zero()
                } else {
                    trimmed.parse().ok()?
                },
                &x.exp + zeros - &shifts[i] - &shifts[j],
            ));
        }
    }
    let Some(base) = values
        .iter()
        .filter(|(n, _)| !n.is_zero())
        .map(|(_, e)| e)
        .min()
    else {
        return Some(true);
    };
    let mut matrix = Vec::new();
    for col in values.chunks(columns.len()) {
        let mut row = Vec::new();
        for (n, exp) in col {
            let power = if n.is_zero() {
                0
            } else {
                (exp - base).to_u32()?
            };
            if power > 4096 {
                return None;
            }
            row.push(n * BigInt::from(10).pow(power));
        }
        matrix.push(row)
    }
    Some(crate::gum::validate(&matrix).is_ok())
}
