//! Bidirectional D-SI column bindings in schema order. The same binding
//! describes scalar and compact syntax; repeated rows retain their order.
use super::super::{payload::Column, SiContent, Xml};
use super::*;
use crate::Real;

pub(super) fn leaf(key: &str, s: String) -> Column {
    Column {
        product_unit: false,
        name: key.into(),
        value: s,
        children: vec![],
    }
}
pub(super) fn group(key: &str, children: Vec<Column>) -> Column {
    Column {
        product_unit: false,
        name: key.into(),
        value: String::new(),
        children,
    }
}
pub(super) fn suffix(compact: bool) -> &'static str {
    if compact {
        "XMLList"
    } else {
        ""
    }
}

impl Binary for SiContent {
    fn pack(&self) -> Result<V> {
        // XSD alone does not check the lengths of parallel D-SI columns.
        self.quantity()?;
        pack_quantity(&self.name, self.children.clone(), &[])
    }
    fn unpack(v: V) -> Result<Self> {
        let node = unpack_quantity(v, &[])?;
        let value = Self {
            name: node.name,
            children: node.children,
        };
        value.quantity()?;
        Ok(value)
    }
}

fn lookup<'a>(cols: &'a [Column], key: &str) -> Option<&'a str> {
    cols.iter()
        .find(|c| c.name == key)
        .map(|c| c.value.as_str())
}

fn pack_quantity(name: &str, mut children: Vec<Column>, defaults: &[Column]) -> Result<V> {
    if matches!(name, "real" | "complex") {
        for (local, shared) in [("unit", "listUnit"), ("unitPhase", "listUnitPhase")] {
            if local == "unitPhase" && lookup(&children, "valuePhase").is_none() {
                continue;
            }
            if lookup(&children, local).is_none() {
                if let Some(unit) = lookup(defaults, shared) {
                    let i = children
                        .iter()
                        .position(|c| {
                            matches!(
                                c.name.as_str(),
                                "value" | "valueImag" | "valuePhase" | "unit"
                            ) && (local == "unit" || c.name == "unit")
                        })
                        .ok_or(Error::Invalid("row unit"))?;
                    children.insert(i + 1, leaf(local, unit.into()));
                }
            }
        }
        if name == "real" {
            children.retain(|c| {
                let shared = match c.name.as_str() {
                    "significantDigit" => "listSignificantDigit".into(),
                    s if s.starts_with("quantityType") => {
                        s.replacen("quantityType", "listQuantityType", 1)
                    }
                    s if s.starts_with("unitPid") => s.replacen("unitPid", "listUnitPid", 1),
                    _ => return true,
                };
                lookup(defaults, &shared) != Some(c.value.as_str())
            });
            if let Some(tag) = direct_reading(&children) {
                return Ok(tag);
            }
        }
    }
    let mut b = Binding {
        packing: true,
        xml: children,
        m: Map::new(),
    };
    b.convert(name)?;
    if !b.xml.is_empty() {
        return Err(Error::Unsupported("D-SI field in mCBOR"));
    }
    b.m.insert("dsi".into(), text(name));
    Ok(object(b.m))
}

fn direct_reading(children: &[Column]) -> Option<V> {
    if children.iter().any(|c| {
        !matches!(
            c.name.as_str(),
            "value" | "unit" | "measurementUncertaintyUnivariate"
        )
    }) {
        return None;
    }
    let mut content = SiContent {
        name: "real".into(),
        children: children.to_vec(),
    };
    if lookup(children, "unit") == Some(r"\var") {
        return None;
    }
    let value = content.children.iter_mut().find(|c| c.name == "value")?;
    let product = value.product_unit;
    value.value = canonical_number(&value.value).ok()?;
    if value.value.contains('e') {
        return None;
    }
    let xml = content.to_xml().ok()?;
    let doc = document(&xml, Limits::default()).ok()?;
    let real = Real::parse(doc.root_element()).ok()?;
    let bytes = real.to_mcbor().ok()?;
    if Real::from_mcbor(&bytes).ok()?.to_xml() != xml {
        return None;
    }
    let mut tag = decode_with_options(&bytes, &DecodeLimits::default(), true).ok()?;
    if product {
        let V::Tag(44252, body) = &mut tag else {
            return None;
        };
        let V::Array(items) = body.as_mut() else {
            return None;
        };
        let unit = items.get_mut(1)?;
        let power = match real.unit() {
            r"\metre\tothe{2}" => 2,
            r"\metre\tothe{3}" => 3,
            _ => return None,
        };
        *unit = V::Array(vec![V::Array(vec![
            V::Int(15.into()),
            V::Int(power.into()),
        ])]);
    }
    Some(tag)
}

fn unpack_quantity(v: V, defaults: &[Column]) -> Result<Column> {
    let mut node = if matches!(v, V::Tag(44252, _)) {
        let real = Real::from_mcbor(&encode(&v)?)?;
        let xml = real.to_xml();
        let mut content = SiContent::read(document(&xml, Limits::default())?.root_element())?;
        if matches!(real.unit(), r"\metre\tothe{2}" | r"\metre\tothe{3}")
            && matches!(
                real.measurement().unit(),
                metrological_cbor::UnitExpr::Product(_)
            )
        {
            content
                .children
                .iter_mut()
                .find(|c| c.name == "value")
                .ok_or(Error::Invalid("reading value"))?
                .product_unit = true;
        }
        group("real", content.children)
    } else {
        let mut b = Binding {
            packing: false,
            xml: vec![],
            m: fields(v)?,
        };
        let name = kind(&mut b.m, "dsi")?;
        b.convert(&name)?;
        empty(b.m)?;
        group(&name, b.xml)
    };
    node.children.retain(|c| match c.name.as_str() {
        "unit" => lookup(defaults, "listUnit") != Some(c.value.as_str()),
        "unitPhase" => lookup(defaults, "listUnitPhase") != Some(c.value.as_str()),
        _ => true,
    });
    Ok(node)
}

#[derive(Clone, Copy)]
enum Scalar {
    String,
    Number,
    Integer,
}
use Scalar::{Integer, Number, String as Str};

pub(super) struct Binding {
    pub packing: bool,
    pub xml: Vec<Column>,
    pub m: Map,
}
impl Binding {
    fn present(&self, xml: &str) -> bool {
        self.xml.iter().any(|c| c.name == xml)
    }
    pub fn remove(&mut self, xml: &str) -> Option<Column> {
        self.xml
            .iter()
            .position(|c| c.name == xml)
            .map(|i| self.xml.remove(i))
    }

    fn scalar(&mut self, xml: &str, key: &str, ty: Scalar, list: bool) -> Result<()> {
        if self.packing {
            if let Some(c) = self.remove(xml) {
                let pack: fn(&str) -> Result<V> = match ty {
                    Str => |s| Ok(text(s)),
                    Number => numeric,
                    Integer => integer,
                };
                let v = if list {
                    tokens(&c.value, pack)?
                } else {
                    pack(&c.value)?
                };
                self.m.insert(key.into(), v);
            }
        } else if let Some(v) = self.m.remove(key) {
            let read = if matches!(ty, Str) { string } else { lexical };
            let s = if list { join(v, read)? } else { read(v)? };
            self.xml.push(leaf(xml, s));
        }
        Ok(())
    }
    fn pid(&mut self, xml: &str, key: &str, compact: bool) -> Result<()> {
        if self.packing {
            for vocab in ["QUDT", "SIDF"] {
                let name = format!("{xml}{vocab}{}", suffix(compact));
                if let Some(c) = self.remove(&name) {
                    let pid = |s: &str| map([("framework", text(vocab)), ("pid", text(s))]);
                    let v = if compact {
                        V::Array(c.value.split_ascii_whitespace().map(pid).collect())
                    } else {
                        pid(&c.value)
                    };
                    self.m.insert(key.into(), v);
                }
            }
        } else if let Some(v) = self.m.remove(key) {
            let mut framework = None;
            let mut values = Vec::new();
            for entry in if compact { array(v)? } else { vec![v] } {
                let mut m = fields(entry)?;
                let f = kind(&mut m, "framework")?;
                if !matches!(f.as_str(), "QUDT" | "SIDF")
                    || framework.as_ref().is_some_and(|p| p != &f)
                {
                    return Err(Error::Invalid("PID framework"));
                }
                framework = Some(f);
                values.push(kind(&mut m, "pid")?);
                empty(m)?;
            }
            let vocab = framework.ok_or(Error::Invalid("empty PID column"))?;
            self.xml.push(leaf(
                &format!("{xml}{vocab}{}", suffix(compact)),
                values.join(" "),
            ));
        }
        Ok(())
    }
    fn members(&mut self, key: &'static str, only: Option<&str>) -> Result<()> {
        if self.packing {
            let (items, defaults): (Vec<_>, Vec<_>) = std::mem::take(&mut self.xml)
                .into_iter()
                .partition(|c| only.is_none_or(|k| k == c.name));
            let values = items
                .into_iter()
                .map(|c| pack_quantity(&c.name, c.children, &defaults))
                .collect::<Result<_>>()?;
            self.m.insert(key.into(), V::Array(values));
            self.xml = defaults;
        } else {
            let start = self.xml.len();
            for v in array(take(&mut self.m, key)?)? {
                let n = unpack_quantity(v, &self.xml[..start])?;
                if only.is_some_and(|k| n.name != k) {
                    return Err(Error::Invalid("list member"));
                }
                self.xml.push(n);
            }
        }
        Ok(())
    }
    fn convert(&mut self, name: &str) -> Result<()> {
        if name == "hybrid" {
            return self.members("representations", None);
        }
        if name == "list" {
            self.scalar("label", "label", Str, false)?;
            self.scalar("dateTime", "dateTime", Str, false)?;
            return self.members("children", None);
        }
        if name == "realList" || name == "complexList" {
            let complex = name == "complexList";
            let child = if complex { "complex" } else { "real" };
            if self.packing {
                self.members("items", Some(child))?;
            }
            self.scalar("label", "label", Str, false)?;
            self.scalar("dateTime", "dateTime", Str, false)?;
            self.pid("listQuantityType", "listQuantityKind", false)?;
            self.scalar("listUnit", "listUnit", Str, false)?;
            self.scalar("listUnitPhase", "listUnitPhase", Str, false)?;
            self.pid("listUnitPid", "listUnitPid", false)?;
            self.pid("listUnitPhPid", "listUnitPhasePid", false)?;
            for k in ["listSignificantDigit", "listsignificantDigit"] {
                self.scalar(k, k, Integer, false)?;
            }
            self.uncertainty(
                if complex {
                    "listBivariateUncertainty"
                } else {
                    "listUnivariateUncertainty"
                },
                false,
            )?;
            if !self.packing {
                self.members("items", Some(child))?;
            }
            return self.uncertainty("multivariateUncertainty", false);
        }
        let compact = name.ends_with("XMLList");
        let complex = matches!(name, "complex" | "complexListXMLList");
        let interval = matches!(name, "realInterval" | "realIntervalXMLList");
        if !matches!(name, "real" | "realListXMLList" | "constant") && !interval && !complex {
            return Err(Error::Invalid("D-SI variant"));
        }
        let key = |s, p| if compact { p } else { s };
        let xml = |s: &str| format!("{s}{}", suffix(compact));
        if complex {
            self.scalar("uniqueIDXMLList", "componentUniqueIds", Str, true)?;
        } else {
            self.scalar(&xml("uniqueID"), key("uniqueId", "uniqueIds"), Str, compact)?;
        }
        self.scalar(&xml("label"), key("label", "labels"), Str, compact)?;
        if !interval {
            self.pid(
                "quantityType",
                key("quantityKind", "quantityKinds"),
                compact,
            )?;
        }
        if complex {
            let polar = if self.packing {
                let polar = self.present(&xml("valueMagnitude"));
                self.m.insert(
                    "form".into(),
                    text(if polar { "polar" } else { "cartesian" }),
                );
                polar
            } else {
                match kind(&mut self.m, "form")?.as_str() {
                    "polar" => true,
                    "cartesian" => false,
                    _ => return Err(Error::Invalid("complex form")),
                }
            };
            self.scalar(
                &xml(if polar { "valueMagnitude" } else { "valueReal" }),
                key("first", "firstComponents"),
                Number,
                compact,
            )?;
            self.scalar(
                &xml(if polar { "valuePhase" } else { "valueImag" }),
                key("second", "secondComponents"),
                Number,
                compact,
            )?;
        } else if interval {
            for (bound, k) in [
                ("Lower", key("lower", "lowerBounds")),
                ("Upper", key("upper", "upperBounds")),
            ] {
                let flag = format!("{k}Inclusive");
                let field = |end: &str| xml(&format!("value{bound}Bound{end}"));
                let included = if self.packing {
                    let yes = self.present(&field("Included"));
                    self.m.insert(flag, V::Bool(yes));
                    yes
                } else {
                    match self.m.remove(&flag) {
                        Some(V::Bool(yes)) => yes,
                        _ => return Err(Error::Invalid("interval bound")),
                    }
                };
                self.scalar(
                    &field(if included { "Included" } else { "Excluded" }),
                    k,
                    Number,
                    compact,
                )?;
            }
        } else {
            self.scalar(&xml("value"), key("value", "values"), Number, compact)?;
        }
        self.scalar(&xml("unit"), key("unit", "units"), Str, compact)?;
        self.scalar(
            &xml("unitPhase"),
            key("unitPhase", "phaseUnits"),
            Str,
            compact,
        )?;
        self.pid("unitPid", key("unitPid", "unitPids"), compact)?;
        self.pid("unitPhPid", key("unitPhasePid", "phaseUnitPids"), compact)?;
        if interval {
            self.pid(
                "quantityType",
                key("quantityKind", "quantityKinds"),
                compact,
            )?;
        }
        self.scalar(
            &xml("significantDigit"),
            key("significantDigit", "significantDigits"),
            Integer,
            compact,
        )?;
        self.scalar(&xml("dateTime"), key("dateTime", "dateTimes"), Str, compact)?;
        if name == "constant" {
            self.scalar("valueStandardMU", "valueStandardMU", Number, false)?;
            self.scalar("uncertainty", "uncertainty", Number, false)?;
            self.parameters()?;
        } else if !interval {
            self.uncertainty(
                if complex {
                    "bivariateUncertainty"
                } else {
                    key("uncertainty", "univariateUncertainties")
                },
                compact,
            )?;
            if compact {
                self.uncertainty("multivariateUncertainty", true)?;
            }
        }
        Ok(())
    }
}
