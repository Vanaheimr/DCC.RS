use crate::{parse_decimal, Decimal, Error, Measurement, Result};
use metrological_cbor::{Distribution, NamedUnit, Prefix, Uncertainty, Unit, UnitExpr};
use roxmltree::Node;

pub(crate) const SI: &str = "https://ptb.de/si";

pub(crate) const UNITS: &[(&str, Unit)] = &[
    ("one", Unit::One),
    ("second", Unit::Second),
    ("metre", Unit::Meter),
    ("gram", Unit::Gram),
    ("ampere", Unit::Ampere),
    ("kelvin", Unit::Kelvin),
    ("mole", Unit::Mole),
    ("candela", Unit::Candela),
    ("hertz", Unit::Hertz),
    ("newton", Unit::Newton),
    ("pascal", Unit::Pascal),
    ("joule", Unit::Joule),
    ("watt", Unit::Watt),
    ("coulomb", Unit::Coulomb),
    ("volt", Unit::Volt),
    ("farad", Unit::Farad),
    ("ohm", Unit::Ohm),
    ("siemens", Unit::Siemens),
    ("weber", Unit::Weber),
    ("tesla", Unit::Tesla),
    ("henry", Unit::Henry),
    ("degreecelsius", Unit::Celsius),
    ("lumen", Unit::Lumen),
    ("lux", Unit::Lux),
    ("becquerel", Unit::Becquerel),
    ("gray", Unit::Gray),
    ("sievert", Unit::Sievert),
    ("katal", Unit::Katal),
    ("radian", Unit::Radian),
    ("steradian", Unit::Steradian),
    ("minute", Unit::Minute),
    ("hour", Unit::Hour),
    ("day", Unit::Day),
    ("degree", Unit::Degree),
    ("litre", Unit::Litre),
    ("tonne", Unit::Tonne),
    ("percent", Unit::Percent),
    ("permille", Unit::Permille),
    ("ppm", Unit::PartsPerMillion),
    ("var", Unit::VoltAmpereReactive),
    ("bit", Unit::Bit),
    ("byte", Unit::Byte),
];

pub(crate) const PREFIXES: &[(&str, Prefix)] = &[
    ("quetta", Prefix::Quetta),
    ("ronna", Prefix::Ronna),
    ("yotta", Prefix::Yotta),
    ("zetta", Prefix::Zetta),
    ("exa", Prefix::Exa),
    ("peta", Prefix::Peta),
    ("tera", Prefix::Tera),
    ("giga", Prefix::Giga),
    ("mega", Prefix::Mega),
    ("kilo", Prefix::Kilo),
    ("hecto", Prefix::Hecto),
    ("deca", Prefix::Deca),
    ("deci", Prefix::Deci),
    ("centi", Prefix::Centi),
    ("milli", Prefix::Milli),
    ("micro", Prefix::Micro),
    ("nano", Prefix::Nano),
    ("pico", Prefix::Pico),
    ("femto", Prefix::Femto),
    ("atto", Prefix::Atto),
    ("zepto", Prefix::Zepto),
    ("yocto", Prefix::Yocto),
    ("ronto", Prefix::Ronto),
    ("quecto", Prefix::Quecto),
];

pub(crate) fn parse_unit(text: &str) -> Result<(Unit, Prefix)> {
    let name = text.strip_prefix('\\').ok_or(Error::Invalid("D-SI unit"))?;
    let (name, prefix) = match name.split_once('\\') {
        Some((p, u)) => (
            u,
            PREFIXES
                .iter()
                .find(|x| x.0 == p)
                .ok_or(Error::Unsupported("compound unit or prefix"))?
                .1,
        ),
        None => (name, Prefix::None),
    };
    let unit = UNITS
        .iter()
        .find(|x| x.0 == name)
        .ok_or(Error::Unsupported("unit"))?
        .1;
    Ok((unit, prefix))
}

pub(crate) fn text(node: Node<'_, '_>) -> Result<String> {
    if node.children().any(|n| n.is_element()) {
        return Err(Error::Invalid("nested element in a scalar field"));
    }
    let s: String = node
        .children()
        .filter(Node::is_text)
        .filter_map(|n| n.text())
        .collect();
    if s.trim().is_empty() {
        return Err(Error::Invalid("empty field"));
    }
    Ok(s)
}

fn fields<'a, 'input>(node: Node<'a, 'input>, names: &[&str]) -> Result<Vec<Node<'a, 'input>>> {
    if node.attributes().len() != 0
        || node
            .children()
            .any(|n| n.is_text() && !n.text().unwrap_or("").trim().is_empty())
    {
        return Err(Error::Unsupported("attributes or mixed D-SI content"));
    }
    let mut previous = None;
    let mut result = Vec::new();
    for child in node.children().filter(Node::is_element) {
        let i = names
            .iter()
            .position(|k| child.has_tag_name((SI, *k)))
            .ok_or(Error::Unsupported("D-SI field"))?;
        if previous.is_some_and(|p| p >= i) || child.attributes().len() != 0 {
            return Err(Error::Invalid("field order, duplicate or attribute"));
        }
        previous = Some(i);
        result.push(child);
    }
    Ok(result)
}

fn uncertainty(node: Node<'_, '_>) -> Result<Uncertainty> {
    let variants = fields(node, &["standardMU", "expandedMU"])?;
    let [mu] = variants.as_slice() else {
        return Err(Error::Invalid("uncertainty choice"));
    };
    let expanded = mu.has_tag_name((SI, "expandedMU"));
    let names = if expanded {
        &[
            "valueExpandedMU",
            "coverageFactor",
            "coverageProbability",
            "distribution",
            "degreesOfFreedom",
        ][..]
    } else {
        &["valueStandardMU", "distribution", "degreesOfFreedom"][..]
    };
    let children = fields(*mu, names)?;
    let get = |name| {
        children
            .iter()
            .find(|n| n.has_tag_name((SI, name)))
            .copied()
            .map(text)
            .transpose()
    };
    let number = |name| -> Result<Decimal> {
        parse_decimal(&get(name)?.ok_or(Error::Invalid("missing uncertainty field"))?)
    };
    let distribution = match get("distribution")?.as_deref() {
        None => None,
        Some("normal") => Some(Distribution::Normal),
        Some("rectangular") => Some(Distribution::Rectangular),
        Some("triangular") => Some(Distribution::Triangular),
        _ => return Err(Error::Unsupported("distribution")),
    };
    let degrees = get("degreesOfFreedom")?
        .map(|s| parse_decimal(&s))
        .transpose()?;
    // D-SI forbids a minus sign on the uncertainty magnitude, even at zero.
    if get(names[0])?.is_some_and(|s| s.starts_with('-')) {
        return Err(Error::Invalid("negative uncertainty magnitude"));
    }
    Ok(Uncertainty::new(
        number(names[0])?,
        expanded.then(|| number("coverageFactor")).transpose()?,
        expanded
            .then(|| number("coverageProbability"))
            .transpose()?,
        distribution,
        degrees,
    )?)
}

/// A single D-SI real quantity, including the original value spelling.
#[derive(Clone, Debug)]
pub struct Real {
    value: String,
    unit: String,
    measurement: Measurement,
}

impl Real {
    /// Construct a finite reading with a single named unit and optional prefix.
    pub fn new(value: &str, unit: &str, uncertainty: Option<Uncertainty>) -> Result<Self> {
        let (base, prefix) = parse_unit(unit)?;
        let reading = Measurement::new(parse_decimal(value)?, base, prefix, uncertainty)?;
        Self::checked(value.to_owned(), unit.to_owned(), reading)
    }

    fn checked(value: String, unit: String, measurement: Measurement) -> Result<Self> {
        if let Some(u) = measurement.uncertainty() {
            let one = Decimal::from_int(1)?;
            if u.coverage_factor().is_some() != u.coverage_probability().is_some()
                || u.coverage_factor()
                    .is_some_and(|k| k.compare_quantity(&one).is_lt())
                || !matches!(
                    u.distribution(),
                    None | Some(
                        Distribution::Normal | Distribution::Rectangular | Distribution::Triangular
                    )
                )
            {
                return Err(Error::Unsupported(
                    "uncertainty outside scalar D-SI profile",
                ));
            }
        }
        Ok(Self {
            value,
            unit,
            measurement,
        })
    }

    pub(crate) fn parse(node: Node<'_, '_>) -> Result<Self> {
        let children = fields(node, &["value", "unit", "measurementUncertaintyUnivariate"])?;
        if children.len() < 2
            || !children[0].has_tag_name((SI, "value"))
            || !children[1].has_tag_name((SI, "unit"))
        {
            return Err(Error::Invalid("expected si:value and si:unit"));
        }
        Self::new(
            &text(children[0])?,
            &text(children[1])?,
            children.get(2).copied().map(uncertainty).transpose()?,
        )
    }

    /// Original value text, including trailing zeros and any explicit minus sign on zero.
    pub fn value(&self) -> &str {
        &self.value
    }

    /// Verbatim D-SI unit spelling.
    pub fn unit(&self) -> &str {
        &self.unit
    }

    /// Exact magnitude and optional uncertainty.
    pub fn measurement(&self) -> &Measurement {
        &self.measurement
    }

    /// Whether this D-SI value is zero with an explicit negative sign.
    pub fn is_negative_zero(&self) -> bool {
        self.value.starts_with('-') && self.measurement.value().is_zero()
    }

    /// Encode tag 44252. A zero integer coefficient cannot carry a negative sign.
    pub fn to_mcbor(&self) -> Result<Vec<u8>> {
        if self.is_negative_zero() {
            return Err(Error::Unsupported("negative zero in tag 44252"));
        }
        Ok(self.measurement.to_cbor()?)
    }

    /// Decode one deterministic tag 44252 and reject fields outside the XML profile.
    pub fn from_mcbor(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > 65536 {
            return Err(Error::Limit("measurement bytes"));
        }
        let m = Measurement::from_cbor(bytes)?;
        if m.to_cbor()? != bytes {
            return Err(Error::Invalid("noncanonical tag 44252"));
        }
        let UnitExpr::Named(NamedUnit::Standard(base)) = m.unit() else {
            return Err(Error::Unsupported("compound or private unit"));
        };
        let name = UNITS
            .iter()
            .find(|x| x.1 == *base)
            .ok_or(Error::Unsupported("unit"))?
            .0;
        let unit = if m.prefix() == Prefix::None {
            format!("\\{name}")
        } else {
            let prefix = PREFIXES
                .iter()
                .find(|x| x.1 == m.prefix())
                .ok_or(Error::Unsupported("prefix"))?
                .0;
            format!("\\{prefix}\\{name}")
        };
        Self::checked(m.value().to_string(), unit, m)
    }

    /// Serialize a standalone si:real fragment. All text is numeric or from a fixed vocabulary.
    pub fn to_xml(&self) -> String {
        let mut xml = format!(
            r#"<si:real xmlns:si="{SI}"><si:value>{}</si:value><si:unit>{}</si:unit>"#,
            self.value, self.unit
        );
        if let Some(u) = self.measurement.uncertainty() {
            let (variant, field) = if u.coverage_factor().is_some() {
                ("expandedMU", "valueExpandedMU")
            } else {
                ("standardMU", "valueStandardMU")
            };
            xml.push_str(&format!(
                "<si:measurementUncertaintyUnivariate><si:{variant}><si:{field}>{}</si:{field}>",
                u.magnitude()
            ));
            if let (Some(k), Some(p)) = (u.coverage_factor(), u.coverage_probability()) {
                xml.push_str(&format!("<si:coverageFactor>{k}</si:coverageFactor><si:coverageProbability>{p}</si:coverageProbability>"));
            }
            if let Some(dist) = u.distribution() {
                xml.push_str(&format!(
                    "<si:distribution>{}</si:distribution>",
                    dist.name()
                ));
            }
            if let Some(df) = u.degrees_of_freedom() {
                xml.push_str(&format!("<si:degreesOfFreedom>{df}</si:degreesOfFreedom>"));
            }
            xml.push_str(&format!(
                "</si:{variant}></si:measurementUncertaintyUnivariate>"
            ));
        }
        xml.push_str("</si:real>");
        xml
    }
}
