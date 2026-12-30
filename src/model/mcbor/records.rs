//! DCC model bindings. The generated list of fields is shared by both directions.
//! Only the differences between the XML grammar and the wire profile live here.
use super::super::*;
use super::values::text;
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};

macro_rules! record {
    ($ty:ident {$($field:ident: $key:literal,)*}) => {
        impl Binary for $ty {
            fn pack(&self)->Result<V>{
                let mut m=Map::new();
                $(let v=self.$field.pack()?;
                  if !matches!(v,V::Undefined) {
                      m.insert($key.into(),v);
                  })*
                pack_record(stringify!($ty),m)
            }
            fn unpack(value:V)->Result<Self>{
                let mut m=unpack_record(stringify!($ty),value)?;
                let result=Self{$($field: Binary::unpack(m.remove($key).unwrap_or(V::Undefined))?,)*};
                empty(m)?;
                Ok(result)
            }
        }
    }
}

fn discriminator(owner: &str) -> &'static str {
    if matches!(owner, "DataEntry" | "ListEntry") {
        "itemKind"
    } else {
        "kind"
    }
}
fn payload<'a>(owner: &str, k: &'a str) -> &'a str {
    if owner == "LocationEntry" && !matches!(k, "further" | "positionCoordinates") {
        "value"
    } else {
        k
    }
}

macro_rules! ordered {
    ($ty:ident {$($variant:ident: $key:literal,)*}) => {
        impl Binary for $ty {
            fn pack(&self)->Result<V>{
                let (key,value)=match self {$(Self::$variant(v)=>($key,v.pack()?),)*};
                Ok(map([(discriminator(stringify!($ty)),text(key)),(payload(stringify!($ty),key),value)]))
            }
            fn unpack(v:V)->Result<Self>{
                let mut m=fields(v)?;
                let key=kind(&mut m,discriminator(stringify!($ty)))?;
                let value=m.remove(payload(stringify!($ty),&key)).ok_or(Error::Invalid("ordered item"))?;
                empty(m)?;
                match key.as_str() {$($key=>Ok(Self::$variant(Binary::unpack(value)?)),)* _=>Err(Error::Invalid("ordered choice"))}
            }
        }
    }
}
include!(concat!(env!("OUT_DIR"), "/binary.rs"));

fn container(ty: &str) -> Option<&'static str> {
    Some(match ty {
        "SoftwareList" => "software",
        "RefTypeDefinitionList" => "refTypeDefinition",
        "MeasuringEquipmentQuantityList" => "measuringEquipmentQuantity",
        "ItemQuantityList" => "itemQuantity",
        "IdentificationList" => "identification",
        "RespPersonList" => "respPerson",
        "StatementList" => "statement",
        "MeasurandList" => "measurand",
        "InformationSourceList" => "informationSource",
        "MeasurandSpecificationList" => "measurandSpecification",
        "UsedMethodList" => "usedMethod",
        "UsedMethodQuantityList" => "usedMethodQuantity",
        "InfluenceConditionList" => "influenceCondition",
        "ResultList" => "result",
        "UncertaintyList" => "uncertainty",
        "MetaDataList" => "metaData",
        "ParameterList" => "parameter",
        "VariableList" => "variable",
        "PrimitiveQuantityList" => "primitiveQuantity",
        "Comment" => "extensions",
        _ => return None,
    })
}

fn names(ty: &str) -> &'static [(&'static str, &'static str)] {
    match ty {
        "Text" => &[("content", "contents")],
        "ItemList" => &[("item", "items"), ("equipmentClass", "equipmentClasses")],
        "MeasuringEquipmentList" => &[
            ("measuringEquipment", "items"),
            ("equipmentClass", "equipmentClasses"),
        ],
        "Item" | "MeasuringEquipment" => &[("equipmentClass", "equipmentClasses")],
        "MeasurementResultList" => &[("measurementResult", "measurementResults")],
        "UsedMethod" => &[
            ("norm", "norms"),
            ("reference", "references"),
            ("link", "links"),
        ],
        "StatementMetaData" => &[
            ("countryCodeISO3166_1", "countryCodesISO3166"),
            ("norm", "norms"),
            ("reference", "references"),
            ("link", "links"),
        ],
        "Data" | "List" | "RichContent" => &[("entries", "items")],
        "Location" => &[("entries", "fields")],
        "RefList" => &[("ref", "refs")],
        "ByteData" => &[("dataBase64", "data")],
        _ => &[],
    }
}

fn bool_value(s: &str) -> Result<V> {
    match s.trim() {
        "true" | "1" => Ok(V::Bool(true)),
        "false" | "0" => Ok(V::Bool(false)),
        _ => Err(Error::Invalid("boolean")),
    }
}
fn bool_text(v: V) -> Result<String> {
    if let V::Bool(b) = v {
        Ok(b.to_string())
    } else {
        Err(Error::Invalid("boolean"))
    }
}

fn primitives(m: &mut Map, encode: bool) -> Result<()> {
    type Conversion = (fn(&str) -> Result<V>, fn(V) -> Result<String>);
    for (key, v) in m.iter_mut() {
        let (pack, unpack): Conversion = match key.as_str() {
            "refId" | "refType" | "conformityXMLList" | "dateTimeXMLList" => {
                (words, |v| join(v, string))
            }
            "validXMLList" => (|s| tokens(s, bool_value), |v| join(v, bool_text)),
            "index" | "listDimension" => (integer, lexical),
            "coverageFactor" | "coverageProbability" => (numeric, lexical),
            "cryptElectronicSeal"
            | "cryptElectronicSignature"
            | "cryptElectronicTimeStamp"
            | "mainSigner"
            | "traceable"
            | "valid"
            | "inValidityRange" => (bool_value, bool_text),
            "dataBase64" => (
                |s| {
                    Ok(V::Bytes(
                        STANDARD
                            .decode(s.split_ascii_whitespace().collect::<String>())
                            .map_err(|_| Error::Invalid("base64"))?,
                    ))
                },
                |v| {
                    if let V::Bytes(b) = v {
                        Ok(STANDARD.encode(b))
                    } else {
                        Err(Error::Invalid("attachment"))
                    }
                },
            ),
            _ => continue,
        };
        let value = std::mem::replace(v, V::Undefined);
        *v = if encode {
            pack(&string(value)?)?
        } else {
            V::Text(unpack(value)?)
        };
    }
    Ok(())
}

const QUANTITIES: &[&str] = &[
    "real",
    "realInterval",
    "complex",
    "constant",
    "hybrid",
    "list",
    "realListXMLList",
    "complexListXMLList",
    "noQuantity",
    "charsXMLList",
];

fn pack_record(ty: &str, mut m: Map) -> Result<V> {
    if ty == "Ref" {
        return Ok(m.remove("refId").unwrap_or(V::Null));
    }
    if ty == "RelativeUncertainty" {
        relative(&mut m, true)?;
    }
    primitives(&mut m, true)?;
    if let Some(key) = container(ty) {
        let items = take(&mut m, key)?;
        if m.is_empty() {
            return Ok(items);
        }
        m.insert("items".into(), items);
    }
    for &(xml, wire) in names(ty) {
        if let Some(v) = m.remove(xml) {
            m.insert(wire.into(), v);
        }
    }
    match ty {
        "Quantity" | "InstrumentQuantity" | "PrimitiveQuantity" => {
            let (key, v) = QUANTITIES
                .iter()
                .find_map(|k| m.remove(*k).map(|v| (*k, v)))
                .ok_or(Error::Invalid("missing quantity"))?;
            let value = match key {
                "noQuantity" => map([("kind", text(key)), ("content", v)]),
                "charsXMLList" => map([("kind", text(key)), ("values", words(&string(v)?)?)]),
                _ => v,
            };
            m.insert("value".into(), value);
        }
        "Formula" | "Variable" => {
            if ty == "Formula" {
                wrap(&mut m, "expression", &["latex", "mathml"]);
            }
            let domain = if ty == "Formula" {
                "codomain"
            } else {
                "domain"
            };
            wrap(&mut m, domain, &["unit", domain]);
        }
        "Uncertainty" => wrap(
            &mut m,
            "content",
            &["relativeUncertainty", "formulaUncertainty"],
        ),
        "RelativeUncertaintyDeprecated" => {
            if let Some(v) = m.remove("relativeUncertaintySingle") {
                return Ok(map([("kind", text("single")), ("real", v)]));
            }
            return Ok(map([
                ("kind", text("xmlList")),
                ("list", take(&mut m, "relativeUncertaintyXmlList")?),
            ]));
        }
        "CustomXml" => {
            let mut list = array(take(&mut m, "extensions")?)?;
            if let Some(v) = list.pop() {
                m.insert("element".into(), v);
            }
        }
        _ => (),
    }
    m.retain(|k, v| {
        !matches!(v,V::Array(a) if a.is_empty()) || matches!(k.as_str(), "items" | "comment")
    });
    Ok(object(m))
}

fn unpack_record(ty: &str, value: V) -> Result<Map> {
    if ty == "Ref" {
        return Ok(if value == V::Null {
            Map::new()
        } else {
            Map::from([("refId".into(), value)])
        });
    }
    let mut m = if let Some(key) = container(ty) {
        if matches!(value, V::Array(_)) {
            return Ok(Map::from([(key.into(), value)]));
        }
        let mut m = fields(value)?;
        let items = take(&mut m, "items")?;
        m.insert(key.into(), items);
        m
    } else {
        fields(value)?
    };
    for &(xml, wire) in names(ty) {
        if let Some(v) = m.remove(wire) {
            m.insert(xml.into(), v);
        }
    }
    primitives(&mut m, false)?;
    match ty {
        "Quantity" | "PrimitiveQuantity" | "InstrumentQuantity" => {
            let v = take(&mut m, "value")?;
            let (key, value) = if matches!(v, V::Tag(44252, _)) {
                ("real".into(), v)
            } else {
                let mut q = fields(v)?;
                if let Some(V::Text(name)) = q.get("dsi") {
                    if !QUANTITIES.contains(&name.as_str()) {
                        return Err(Error::Invalid("D-SI quantity"));
                    }
                    (name.clone(), object(q))
                } else {
                    let key = kind(&mut q, "kind")?;
                    let value = match key.as_str() {
                        "noQuantity" => take(&mut q, "content")?,
                        "charsXMLList" => V::Text(join(take(&mut q, "values")?, string)?),
                        _ => return Err(Error::Invalid("quantity choice")),
                    };
                    empty(q)?;
                    (key, value)
                }
            };
            m.insert(key, value);
        }
        "Formula" | "Variable" => {
            if ty == "Formula" {
                unwrap_choice(&mut m, "expression", &["latex", "mathml"])?;
            }
            let key = if ty == "Variable" {
                "domain"
            } else {
                "codomain"
            };
            unwrap_choice(&mut m, key, &["unit", key])?;
        }
        "Uncertainty" => unwrap_choice(
            &mut m,
            "content",
            &["relativeUncertainty", "formulaUncertainty"],
        )?,
        "RelativeUncertaintyDeprecated" => {
            let (k, v) = match kind(&mut m, "kind")?.as_str() {
                "single" => ("relativeUncertaintySingle", take(&mut m, "real")?),
                "xmlList" => ("relativeUncertaintyXmlList", take(&mut m, "list")?),
                _ => return Err(Error::Invalid("legacy relative uncertainty")),
            };
            m.insert(k.into(), v);
        }
        "RelativeUncertainty" => relative(&mut m, false)?,
        "CustomXml" => {
            if let Some(v) = m.remove("element") {
                m.insert("extensions".into(), V::Array(vec![v]));
            }
        }
        _ => (),
    }
    Ok(m)
}

fn choice_payload(key: &str) -> &str {
    if matches!(key, "domain" | "codomain") {
        "quantities"
    } else {
        key
    }
}
fn wrap(m: &mut Map, key: &str, choices: &[&str]) {
    for &name in choices {
        if let Some(value) = m.remove(name) {
            m.insert(
                key.into(),
                map([("kind", text(name)), (choice_payload(name), value)]),
            );
            break;
        }
    }
}
fn unwrap_choice(m: &mut Map, key: &str, choices: &[&str]) -> Result<()> {
    if let Some(value) = m.remove(key) {
        let mut choice = fields(value)?;
        let name = kind(&mut choice, "kind")?;
        if !choices.contains(&name.as_str()) {
            return Err(Error::Invalid("DCC choice"));
        }
        let v = choice
            .remove(choice_payload(&name))
            .ok_or(Error::Invalid("choice payload"))?;
        empty(choice)?;
        m.insert(name, v);
    }
    Ok(())
}

fn relative(m: &mut Map, encode: bool) -> Result<()> {
    let compact = if encode {
        let list = m.contains_key("relativeUncertaintyValueXMLList");
        m.insert("mode".into(), text(if list { "xmlList" } else { "single" }));
        list
    } else {
        match kind(m, "mode")?.as_str() {
            "single" => false,
            "xmlList" => true,
            _ => return Err(Error::Invalid("relative uncertainty mode")),
        }
    };
    for (name, key, number) in [
        ("relativeUncertaintyValue", "values", true),
        ("unitRelativeUncertainty", "units", false),
        ("coverageFactor", "coverageFactors", true),
        ("coverageProbability", "coverageProbabilities", true),
        ("distribution", "distributions", false),
    ] {
        let xml = format!("{name}{}", if compact { "XMLList" } else { "" });
        if encode {
            if let Some(v) = m.remove(&xml) {
                let s = string(v)?;
                m.insert(
                    key.into(),
                    if number {
                        tokens(&s, numeric)?
                    } else {
                        words(&s)?
                    },
                );
            }
        } else if let Some(v) = m.remove(key) {
            if !compact && !matches!(&v,V::Array(a) if a.len()==1) {
                return Err(Error::Invalid("relative uncertainty length"));
            }
            m.insert(
                xml,
                V::Text(join(v, if number { lexical } else { string })?),
            );
        }
    }
    Ok(())
}
