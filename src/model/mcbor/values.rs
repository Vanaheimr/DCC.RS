use super::*;
use crate::{dsi::Number, Decimal};

pub(super) type Map = BTreeMap<String, V>;
pub(super) fn fields(v: V) -> Result<Map> {
    let V::Map(entries) = v else {
        return Err(Error::Invalid("expected CBOR map"));
    };
    entries
        .into_iter()
        .map(|(k, v)| Ok((string(k)?, v)))
        .collect()
}
pub(super) fn object(m: Map) -> V {
    V::Map(m.into_iter().map(|(k, v)| (V::Text(k), v)).collect())
}
pub(super) fn map<const N: usize>(pairs: [(&str, V); N]) -> V {
    V::Map(pairs.into_iter().map(|(k, v)| (text(k), v)).collect())
}
pub(super) fn array(v: V) -> Result<Vec<V>> {
    if let V::Array(a) = v {
        Ok(a)
    } else {
        Err(Error::Invalid("expected CBOR array"))
    }
}
pub(super) fn string(v: V) -> Result<String> {
    if let V::Text(s) = v {
        Ok(s)
    } else {
        Err(Error::Invalid("expected CBOR text"))
    }
}
pub(super) fn text(s: &str) -> V {
    V::Text(s.to_owned())
}
pub(super) fn take(m: &mut Map, key: &'static str) -> Result<V> {
    m.remove(key).ok_or(Error::Invalid(key))
}
pub(super) fn kind(m: &mut Map, key: &'static str) -> Result<String> {
    string(take(m, key)?)
}
pub(super) fn empty(m: Map) -> Result<()> {
    if m.is_empty() {
        Ok(())
    } else {
        Err(Error::Invalid("unrecognized or competing map fields"))
    }
}
pub(super) fn tokens(s: &str, conv: fn(&str) -> Result<V>) -> Result<V> {
    Ok(V::Array(
        s.split_ascii_whitespace()
            .map(conv)
            .collect::<Result<_>>()?,
    ))
}
pub(super) fn join(v: V, conv: fn(V) -> Result<String>) -> Result<String> {
    Ok(array(v)?
        .into_iter()
        .map(conv)
        .collect::<Result<Vec<_>>>()?
        .join(" "))
}
pub(super) fn words(s: &str) -> Result<V> {
    tokens(s, |x| Ok(text(x)))
}
pub(super) fn integer(s: &str) -> Result<V> {
    Ok(V::Int(
        s.trim()
            .parse::<i64>()
            .map_err(|_| Error::Invalid("integer"))?
            .into(),
    ))
}
pub(super) fn numeric(s: &str) -> Result<V> {
    let s = s.trim();
    match s {
        "INF" => Ok(V::Float(f64::INFINITY)),
        "NaN" => Ok(V::Float(f64::NAN)),
        _ => {
            let n = s.parse::<Number>()?;
            let d = n.decimal().ok_or(Error::Invalid("finite decimal"))?;
            if n.is_negative_zero() {
                if d.exponent() < -28 {
                    return Err(Error::Limit("negative zero scale"));
                }
                return Ok(text(&format!("-{d}")));
            }
            // Measurement decimals expand positive powers into integers.
            // In a document preserve the scientific scale separately.
            if let Some((mantissa, power)) = s.split_once(['e', 'E']) {
                let frac = mantissa
                    .split_once('.')
                    .map_or(0, |(_, digits)| digits.len());
                let exp = power
                    .parse::<i64>()
                    .ok()
                    .and_then(|n| n.checked_sub(frac as i64))
                    .filter(|n| (-2048..=2048).contains(n))
                    .ok_or(Error::Limit("decimal exponent"))?;
                if exp > 0 {
                    let coefficient = crate::parse_decimal(mantissa)?.coefficient().clone();
                    return Ok(V::Tag(
                        4,
                        Box::new(V::Array(vec![V::Int(exp.into()), V::Int(coefficient)])),
                    ));
                }
            }
            Ok(V::from_decimal(d))
        }
    }
}
pub(super) fn lexical(v: V) -> Result<String> {
    match v {
        V::Int(n) => Ok(n.to_string()),
        V::Tag(4, pair) => {
            let [V::Int(e), V::Int(n)]: [V; 2] = array(*pair)?
                .try_into()
                .map_err(|_| Error::Invalid("decimal pair"))?
            else {
                return Err(Error::Invalid("decimal fraction"));
            };
            let exp = e
                .to_i64()
                .filter(|e| (-2048..=2048).contains(e) && *e != 0)
                .ok_or(Error::Limit("decimal exponent"))?;
            if exp > 0 {
                return Ok(format!("{n}e{exp}"));
            }
            Ok(Decimal::from_parts(n, exp as i32)?.to_string())
        }
        V::Float(n) if n.is_nan() => Ok("NaN".into()),
        V::Float(n) if n == f64::INFINITY => Ok("INF".into()),
        V::Text(s)
            if s == "-0"
                || (s.starts_with("-0.")
                    && (4..=31).contains(&s.len())
                    && s.as_bytes()[3..].iter().all(|b| *b == b'0')) =>
        {
            Ok(s)
        }
        _ => Err(Error::Invalid("D-SI number")),
    }
}

pub(super) trait Binary: Sized {
    fn pack(&self) -> Result<V>;
    fn unpack(v: V) -> Result<Self>;
}
impl Binary for String {
    fn pack(&self) -> Result<V> {
        Ok(text(self))
    }
    fn unpack(v: V) -> Result<Self> {
        string(v)
    }
}
impl<T: Binary> Binary for Box<T> {
    fn pack(&self) -> Result<V> {
        self.as_ref().pack()
    }
    fn unpack(v: V) -> Result<Self> {
        Ok(Box::new(T::unpack(v)?))
    }
}
impl<T: Binary> Binary for Option<T> {
    fn pack(&self) -> Result<V> {
        self.as_ref()
            .map(Binary::pack)
            .transpose()
            .map(|v| v.unwrap_or(V::Undefined))
    }
    fn unpack(v: V) -> Result<Self> {
        if matches!(v, V::Undefined) {
            Ok(None)
        } else {
            T::unpack(v).map(Some)
        }
    }
}
impl<T: Binary> Binary for Vec<T> {
    fn pack(&self) -> Result<V> {
        Ok(V::Array(
            self.iter().map(Binary::pack).collect::<Result<_>>()?,
        ))
    }
    fn unpack(v: V) -> Result<Self> {
        if matches!(v, V::Undefined) {
            Ok(Vec::new())
        } else {
            array(v)?.into_iter().map(T::unpack).collect()
        }
    }
}
