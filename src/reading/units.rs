//! Reversible D-SI spellings for tag 44252. A CBOR prefix applies to the
//! entire reading, so it can only be folded onto a first factor of power one.
use super::{Error, NamedUnit, Prefix, Result, Unit, UnitExpr, PREFIXES, UNITS};
use metrological_cbor::{UnitExponent, UnitFactor};

const PRODUCTS: &[(&str, Unit)] = &[
    (r"watt\hour", Unit::WattHour),
    (r"ampere\hour", Unit::AmpereHour),
    (r"volt\ampere", Unit::VoltAmpere),
    (r"volt\ampere\hour", Unit::VoltAmpereReactiveHour),
    (r"bit\second\tothe{-1}", Unit::BitPerSecond),
    (r"byte\second\tothe{-1}", Unit::BytePerSecond),
    (r"metre\tothe{2}", Unit::SquareMeter),
    (r"metre\tothe{3}", Unit::CubicMeter),
];

fn power(s: &str) -> Result<UnitExponent> {
    let bad = |_| Error::Invalid("unit exponent");
    Ok(if let Some((a, b)) = s.split_once('/') {
        UnitExponent::rational(a.parse().map_err(bad)?, b.parse().map_err(bad)?)?
    } else {
        UnitExponent::int(s.parse().map_err(bad)?)?
    })
}

pub(super) fn parse(text: &str) -> Result<(UnitExpr, Prefix)> {
    let raw = text.strip_prefix('\\').ok_or(Error::Invalid("unit"))?;
    let (mut prefix, mut rest) = (Prefix::None, raw);
    if let Some((p, tail)) = raw.split_once('\\') {
        if let Some((_, found)) = PREFIXES.iter().find(|x| x.0 == p) {
            prefix = *found;
            rest = tail;
        }
    }
    if let Some((_, base)) = PRODUCTS.iter().find(|x| x.0 == rest) {
        if prefix != Prefix::None && matches!(base, Unit::SquareMeter | Unit::CubicMeter) {
            return Err(Error::Unsupported("prefixed power"));
        }
        return Ok((UnitExpr::named(*base), prefix));
    }
    let mut parts = rest.split('\\').peekable();
    let mut factors = Vec::new();
    while let Some(name) = parts.next() {
        let base = if factors.is_empty() && prefix == Prefix::None && name == "kilogram" {
            prefix = Prefix::Kilo;
            Unit::Gram
        } else {
            UNITS
                .iter()
                .find(|x| x.0 == name)
                .ok_or(Error::Unsupported("unit factor"))?
                .1
        };
        let mut exponent = UnitExponent::Int(1);
        if let Some(s) = parts
            .peek()
            .and_then(|v| v.strip_prefix("tothe{"))
            .and_then(|v| v.strip_suffix('}'))
        {
            exponent = power(s)?;
            parts.next();
        }
        if factors.is_empty() && prefix != Prefix::None && !exponent.is_one() {
            return Err(Error::Unsupported("prefixed power"));
        }
        factors.push(UnitFactor::new(base, exponent));
    }
    if factors.len() == 1 && factors[0].exponent.is_one() {
        return Ok((UnitExpr::Named(factors.remove(0).unit), prefix));
    }
    Ok((UnitExpr::product(factors)?, prefix))
}

pub(super) fn format(unit: &UnitExpr, prefix: Prefix) -> Result<String> {
    let mut out = String::new();
    let mut push = |named: &NamedUnit, exp: UnitExponent| -> Result<()> {
        let NamedUnit::Standard(base) = named else {
            return Err(Error::Unsupported("private unit"));
        };
        let p = if out.is_empty() { prefix } else { Prefix::None };
        if p != Prefix::None
            && (!exp.is_one() || matches!(base, Unit::SquareMeter | Unit::CubicMeter))
        {
            return Err(Error::Unsupported("prefixed power"));
        }
        if p == Prefix::Kilo && *base == Unit::Gram {
            out.push_str(r"\kilogram");
        } else {
            if p != Prefix::None {
                out.push('\\');
                out.push_str(
                    PREFIXES
                        .iter()
                        .find(|x| x.1 == p)
                        .ok_or(Error::Unsupported("prefix"))?
                        .0,
                );
            }
            out.push('\\');
            out.push_str(
                UNITS
                    .iter()
                    .chain(PRODUCTS)
                    .find(|x| x.1 == *base)
                    .ok_or(Error::Unsupported("unit"))?
                    .0,
            );
        }
        match exp {
            UnitExponent::Int(1) => (),
            UnitExponent::Int(n) => out.push_str(&format!(r"\tothe{{{n}}}")),
            UnitExponent::Rational(n, d) => out.push_str(&format!(r"\tothe{{{n}/{d}}}")),
        }
        Ok(())
    };
    match unit {
        UnitExpr::Named(base) => push(base, UnitExponent::Int(1))?,
        UnitExpr::Product(factors) => {
            for factor in factors {
                push(&factor.unit, factor.exponent)?;
            }
        }
    }
    Ok(out)
}
