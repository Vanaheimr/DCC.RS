//! Scalar mCBOR-DCC fallback for signed zero. Plain tag 44252 remains unchanged.
use crate::{Decimal, Distribution, Error, Real, Result, Uncertainty};
use metrological_cbor::{decode_with_options, encode, CborValue as Cbor, DecodeLimits};

fn text(s: &str) -> Cbor {
    Cbor::Text(s.to_owned())
}

fn decimal(value: &Cbor) -> Result<Decimal> {
    match value {
        Cbor::Int(n) => Ok(Decimal::from_int(n.clone())?),
        Cbor::Tag(4, pair) => {
            if let Cbor::Array(items) = pair.as_ref() {
                if let [Cbor::Int(exp), Cbor::Int(n)] = items.as_slice() {
                    if let Some(e) = exp.to_i64().filter(|e| (-10000..0).contains(e)) {
                        return Ok(Decimal::from_parts(n.clone(), e as i32)?);
                    }
                }
            }
            Err(Error::Invalid("decimal fraction"))
        }
        _ => Err(Error::Invalid("D-SI decimal")),
    }
}

fn field<'a>(map: &'a Cbor, key: &str) -> Option<&'a Cbor> {
    let Cbor::Map(entries) = map else { return None };
    entries
        .iter()
        .find_map(|(name, v)| matches!(name, Cbor::Text(s) if s == key).then_some(v))
}

fn required<'a>(map: &'a Cbor, key: &'static str) -> Result<&'a Cbor> {
    field(map, key).ok_or(Error::Invalid(key))
}

fn encode_mu(u: &Uncertainty) -> Cbor {
    let expanded = u.coverage_factor().is_some();
    let mut fields = vec![
        (
            text("kind"),
            text(if expanded { "expandedMU" } else { "standardMU" }),
        ),
        (
            text(if expanded {
                "valueExpandedMU"
            } else {
                "valueStandardMU"
            }),
            Cbor::from_decimal(u.magnitude()),
        ),
    ];
    for (name, value) in [
        ("coverageFactor", u.coverage_factor()),
        ("coverageProbability", u.coverage_probability()),
        ("degreesOfFreedom", u.degrees_of_freedom()),
    ] {
        if let Some(x) = value {
            fields.push((text(name), Cbor::from_decimal(x)));
        }
    }
    if let Some(dist) = u.distribution() {
        fields.push((text("distribution"), text(dist.name())));
    }
    Cbor::Map(fields)
}

fn decode_mu(map: &Cbor) -> Result<Uncertainty> {
    let key = match required(map, "kind")? {
        Cbor::Text(kind) if kind == "standardMU" => "valueStandardMU",
        Cbor::Text(kind) if kind == "expandedMU" => "valueExpandedMU",
        _ => return Err(Error::Unsupported("uncertainty kind")),
    };
    let magnitude = decimal(required(map, key)?)?;
    let dist = match field(map, "distribution") {
        None => None,
        Some(Cbor::Text(s)) if s == "normal" => Some(Distribution::Normal),
        Some(Cbor::Text(s)) if s == "rectangular" => Some(Distribution::Rectangular),
        Some(Cbor::Text(s)) if s == "triangular" => Some(Distribution::Triangular),
        _ => return Err(Error::Unsupported("distribution")),
    };
    let optional = |name| field(map, name).map(decimal).transpose();
    Ok(Uncertainty::new(
        magnitude,
        optional("coverageFactor")?,
        optional("coverageProbability")?,
        dist,
        optional("degreesOfFreedom")?,
    )?)
}

impl Real {
    /// Encode a standalone mCBOR-DCC reading. Use the extended map if tag 44252 loses a sign.
    pub fn to_dcc_mcbor(&self) -> Result<Vec<u8>> {
        if !self.is_negative_zero() {
            return self.to_mcbor();
        }
        let m = self.measurement();
        if m.value().exponent() < -28 {
            return Err(Error::Limit("negative zero scale"));
        }
        let mut fields = vec![
            (text("dsi"), text("real")),
            (text("unit"), text(self.unit())),
            (text("value"), text(&format!("-{}", m.value()))),
        ];
        if let Some(u) = m.uncertainty() {
            fields.push((text("uncertainty"), encode_mu(u)));
        }
        Ok(encode(&Cbor::Map(fields))?)
    }

    /// Decode the canonical scalar subset. Reject unrepresented fields and alternate encodings.
    pub fn from_dcc_mcbor(bytes: &[u8]) -> Result<Self> {
        if !bytes.first().is_some_and(|b| b >> 5 == 5) {
            return Self::from_mcbor(bytes);
        }
        let map = decode_with_options(
            bytes,
            &DecodeLimits {
                max_depth: 6,
                max_items: 64,
                max_map_pairs: 8,
                max_array_items: 2,
                max_input_bytes: Some(65536),
                ..DecodeLimits::default()
            },
            true,
        )?;
        let Cbor::Text(unit) = required(&map, "unit")? else {
            return Err(Error::Invalid("unit"));
        };
        let Cbor::Text(token) = required(&map, "value")? else {
            return Err(Error::Invalid("expected negative zero"));
        };
        if token.len() > 31 || !token.starts_with("-0") {
            return Err(Error::Invalid("negative zero"));
        }
        let mu = field(&map, "uncertainty").map(decode_mu).transpose()?;
        let real = Self::new(token, unit, mu)?;
        if !real.is_negative_zero() || real.to_dcc_mcbor()? != bytes {
            return Err(Error::Invalid("noncanonical or unsupported DsiRealMap"));
        }
        Ok(real)
    }
}
