//! Scalar, shared, column-wise and joint D-SI uncertainties.
use super::super::payload::Column;
use super::{
    si::{group, leaf, suffix, Binding},
    *,
};

const PARAMETERS: &[(&str, &str)] = &[
    ("distribution", "distribution"),
    ("distrParameter1", "distributionParameter1"),
    ("distrParameter2", "distributionParameter2"),
    ("degreesOfFreedom", "degreesOfFreedom"),
];
const MU: &[(&str, &str)] = &[
    ("valueStandardMU", "valueStandardMU"),
    ("valueExpandedMU", "valueExpandedMU"),
    ("standardUnc", "valueStandardMU"),
    ("uncertainty", "valueExpandedMU"),
    ("intervalMin", "intervalMin"),
    ("intervalMax", "intervalMax"),
    ("coverageFactor", "coverageFactor"),
    ("coverageProbability", "coverageProbability"),
];
const TYPO: &str = "measurementUncertaintyUnivaraite";

fn pack_corr(c: &Column) -> Result<V> {
    let [values, ids] = c.children.as_slice() else {
        return Err(Error::Invalid("correlations"));
    };
    Ok(map([
        ("values", tokens(&values.value, numeric)?),
        ("correlatedQuantityIds", words(&ids.value)?),
    ]))
}
fn unpack_corr(v: V) -> Result<Column> {
    let mut m = fields(v)?;
    let data = vec![
        leaf("valueCorrelation", join(take(&mut m, "values")?, lexical)?),
        leaf(
            "correlatedQuantityID",
            join(take(&mut m, "correlatedQuantityIds")?, string)?,
        ),
    ];
    empty(m)?;
    Ok(group("correlations", data))
}
impl Binding {
    pub fn parameters(&mut self) -> Result<()> {
        for &(xml, key) in PARAMETERS {
            if self.packing {
                if let Some(c) = self.remove(xml) {
                    self.m.insert(
                        key.into(),
                        if xml == "distribution" {
                            text(&c.value)
                        } else {
                            numeric(&c.value)?
                        },
                    );
                }
            } else if let Some(v) = self.m.remove(key) {
                self.xml.push(leaf(
                    xml,
                    if xml == "distribution" {
                        string(v)?
                    } else {
                        lexical(v)?
                    },
                ));
            }
        }
        if self.packing {
            if let Some(c) = self.remove("correlations") {
                self.m.insert("correlations".into(), pack_corr(&c)?);
            }
        } else if let Some(v) = self.m.remove("correlations") {
            self.xml.push(unpack_corr(v)?);
        }
        Ok(())
    }

    pub fn uncertainty(&mut self, slot: &'static str, compact: bool) -> Result<()> {
        let (wrapper, historical) = match slot {
            "uncertainty" => ("measurementUncertaintyUnivariate", TYPO),
            "univariateUncertainties" => ("measurementUncertaintyUnivariate", ""),
            "bivariateUncertainty" => ("measurementUncertaintyBivariate", ""),
            "multivariateUncertainty" => ("measurementUncertaintyMultivariate", ""),
            "listUnivariateUncertainty" => {
                ("listMeasurementUncertaintyUnivariate", "listUnivariateUnc")
            }
            "listBivariateUncertainty" => {
                ("listMeasurementUncertaintyBivariate", "listBivariateUnc")
            }
            _ => return Err(Error::Invalid("uncertainty placement")),
        };
        let wrapper = format!("{wrapper}{}", suffix(compact));
        let many = slot == "univariateUncertainties";
        let alternate = if historical == "listBivariateUnc" {
            slot
        } else {
            historical
        };
        if self.packing {
            let (key, body) = if let Some(mut c) = self.remove(&wrapper) {
                (
                    slot,
                    c.children
                        .pop()
                        .ok_or(Error::Invalid("uncertainty wrapper"))?,
                )
            } else if let Some(mut c) = self.remove(historical) {
                if historical == "listBivariateUnc" && c.children.is_empty() {
                    self.m.insert("emptyListBivariateUnc".into(), V::Bool(true));
                    return Ok(());
                }
                (
                    alternate,
                    c.children
                        .pop()
                        .ok_or(Error::Invalid("historical wrapper"))?,
                )
            } else {
                let alternatives = match slot {
                    "uncertainty" | "univariateUncertainties" => {
                        ["expandedUnc", "coverageInterval"]
                    }
                    "bivariateUncertainty" if !compact => {
                        ["ellipsoidalRegion", "rectangularRegion"]
                    }
                    "multivariateUncertainty" => ["ellipsoidalRegion", "rectangularRegion"],
                    _ => return Ok(()),
                };
                let Some(c) = alternatives
                    .iter()
                    .find_map(|k| self.remove(&format!("{k}{}", suffix(compact))))
                else {
                    return Ok(());
                };
                (slot, c)
            };
            self.m.insert(key.into(), pack_mu(&body, many)?);
        } else {
            if slot == "listBivariateUncertainty"
                && self.m.remove("emptyListBivariateUnc") == Some(V::Bool(true))
            {
                self.xml.push(group("listBivariateUnc", vec![]));
                return Ok(());
            }
            let (v, old) = if let Some(v) = self.m.remove(slot) {
                (v, false)
            } else if !alternate.is_empty() {
                let Some(v) = self.m.remove(alternate) else {
                    return Ok(());
                };
                (v, true)
            } else {
                return Ok(());
            };
            let body = unpack_mu(
                v,
                many,
                compact,
                slot.contains("bivariate") || slot.contains("Bivariate"),
            )?;
            let legacy = matches!(
                body.name.trim_end_matches("XMLList"),
                "expandedUnc" | "coverageInterval" | "ellipsoidalRegion" | "rectangularRegion"
            );
            if old || (legacy && slot == "listBivariateUncertainty") {
                self.xml.push(group(historical, vec![body]));
            } else if legacy && slot != "listUnivariateUncertainty" {
                self.xml.push(body);
            } else {
                self.xml.push(group(&wrapper, vec![body]));
            }
        }
        Ok(())
    }
}

fn dependency(c: &Column) -> Result<V> {
    let mut m = Map::from([("kind".into(), text("dependenciesMU"))]);
    for item in &c.children {
        let (key, v) = match item.name.as_str() {
            "label" => ("labels", words(&item.value)?),
            "inputQuantityID" => ("inputQuantityIds", words(&item.value)?),
            "valueContributionMU" => ("valueContributionsMU", tokens(&item.value, numeric)?),
            "valueStandardMU" | "effectiveDegreesOfFreedom" => {
                (item.name.as_str(), numeric(&item.value)?)
            }
            _ => return Err(Error::Invalid("dependency")),
        };
        m.insert(key.into(), v);
    }
    Ok(object(m))
}
fn restore_dependency(v: V) -> Result<Column> {
    let mut m = fields(v)?;
    if kind(&mut m, "kind")? != "dependenciesMU" {
        return Err(Error::Invalid("dependency kind"));
    }
    let mut cols = vec![];
    for (xml, key) in [
        ("valueStandardMU", "valueStandardMU"),
        ("label", "labels"),
        ("inputQuantityID", "inputQuantityIds"),
        ("valueContributionMU", "valueContributionsMU"),
        ("effectiveDegreesOfFreedom", "effectiveDegreesOfFreedom"),
    ] {
        if let Some(v) = m.remove(key) {
            let s = match key {
                "labels" | "inputQuantityIds" => join(v, string)?,
                "valueContributionsMU" => join(v, lexical)?,
                _ => lexical(v)?,
            };
            cols.push(leaf(xml, s));
        }
    }
    empty(m)?;
    Ok(group("dependenciesMU", cols))
}

fn pack_mu(body: &Column, many: bool) -> Result<V> {
    let name = body.name.trim_end_matches("XMLList");
    if name == "dependenciesMU" {
        return if many {
            Ok(V::Array(
                body.children
                    .iter()
                    .map(dependency)
                    .collect::<Result<_>>()?,
            ))
        } else {
            dependency(body)
        };
    }
    if name.ends_with("DependenciesMU") {
        let deps = body
            .children
            .iter()
            .map(dependency)
            .collect::<Result<_>>()?;
        return Ok(map([
            ("kind", text("multiDependenciesMU")),
            ("dependencies", V::Array(deps)),
        ]));
    }
    let mut base = Map::new();
    if name.contains("Region") {
        base.insert(
            "regionKind".into(),
            text(if name.starts_with("ellipsoidal") {
                "ellipsoidal"
            } else {
                "rectangular"
            }),
        );
        base.insert(
            "kind".into(),
            text(if name.ends_with("MU") {
                "regionMU"
            } else {
                "legacyRegion"
            }),
        );
    } else {
        base.insert("kind".into(), text(name));
    }
    let mut cols = Vec::new();
    let mut rows = 1;
    for c in &body.children {
        let xml = c.name.trim_end_matches("XMLList");
        if xml == "covarianceMatrix" {
            base.insert("covarianceMatrix".into(), matrix(c)?);
            continue;
        }
        if xml == "correlations" {
            base.insert("correlations".into(), pack_corr(c)?);
            continue;
        }
        let key = MU
            .iter()
            .chain(PARAMETERS)
            .find(|(k, _)| *k == xml)
            .ok_or(Error::Invalid("uncertainty field"))?
            .1;
        let values = if many {
            c.value.split_ascii_whitespace().collect::<Vec<_>>()
        } else {
            vec![c.value.as_str()]
        };
        rows = rows.max(values.len());
        cols.push((key, values));
    }
    let mut out = vec![];
    for i in 0..rows {
        let mut m = base.clone();
        for (key, col) in &cols {
            let value = *col
                .get(if col.len() == 1 { 0 } else { i })
                .ok_or(Error::Invalid("uncertainty column"))?;
            if *key == "coverageProbability" && value == "NaN" {
                continue;
            }
            m.insert(
                (*key).into(),
                if *key == "distribution" {
                    text(value)
                } else {
                    numeric(value)?
                },
            );
        }
        out.push(object(m));
    }
    if many {
        Ok(V::Array(out))
    } else {
        out.pop().ok_or(Error::Invalid("empty uncertainty"))
    }
}

fn unpack_mu(v: V, many: bool, compact: bool, bivariate: bool) -> Result<Column> {
    let values = if many { array(v)? } else { vec![v] };
    let mut rows = values.into_iter().map(fields).collect::<Result<Vec<_>>>()?;
    let Some(V::Text(name)) = rows.first().and_then(|r| r.get("kind")).cloned() else {
        return Err(Error::Invalid("uncertainty kind"));
    };
    let ext = suffix(compact);
    if name == "dependenciesMU" {
        let mut deps = rows
            .into_iter()
            .map(|m| restore_dependency(object(m)))
            .collect::<Result<Vec<_>>>()?;
        return if many {
            Ok(group("dependenciesMUXMLList", deps))
        } else {
            deps.pop().ok_or(Error::Invalid("missing dependency"))
        };
    }
    for row in &mut rows {
        if kind(row, "kind")? != name {
            return Err(Error::Invalid("mixed uncertainties"));
        }
    }
    if name == "multiDependenciesMU" {
        let deps = array(take(&mut rows[0], "dependencies")?)?
            .into_iter()
            .map(restore_dependency)
            .collect::<Result<_>>()?;
        let label = if bivariate {
            "bivariateDependenciesMU"
        } else {
            "multiDependenciesMU"
        };
        return Ok(group(&format!("{label}{ext}"), deps));
    }
    let mut cols = Vec::new();
    let legacy = matches!(
        name.as_str(),
        "legacyRegion" | "expandedUnc" | "coverageInterval"
    );
    let columnar = compact && name != "legacyRegion";
    let label = match name.as_str() {
        "regionMU" | "legacyRegion" => {
            let shape = kind(&mut rows[0], "regionKind")?;
            if !matches!(shape.as_str(), "ellipsoidal" | "rectangular") {
                return Err(Error::Invalid("region shape"));
            }
            cols.push(restore_matrix(
                take(&mut rows[0], "covarianceMatrix")?,
                columnar,
            )?);
            format!("{shape}Region{}{ext}", if legacy { "" } else { "MU" })
        }
        "standardMU" | "expandedMU" | "coverageIntervalMU" | "expandedUnc" | "coverageInterval" => {
            format!("{name}{ext}")
        }
        _ => return Err(Error::Invalid("uncertainty kind")),
    };
    for &(xml, key) in MU.iter().chain(PARAMETERS) {
        if matches!(key, "valueStandardMU" | "valueExpandedMU") && (xml != key) != legacy {
            continue;
        }
        let probability = key == "coverageProbability" && name != "standardMU";
        let mut tokens = Vec::new();
        for row in &mut rows {
            if let Some(v) = row.remove(key) {
                tokens.push(if key == "distribution" {
                    string(v)?
                } else {
                    lexical(v)?
                });
            } else if probability {
                tokens.push("NaN".into());
            }
        }
        if tokens.is_empty() {
            continue;
        }
        if tokens.len() != rows.len() {
            return Err(Error::Invalid("partial uncertainty column"));
        }
        if !matches!(
            key,
            "valueStandardMU" | "valueExpandedMU" | "intervalMin" | "intervalMax"
        ) && tokens.iter().all(|t| t == &tokens[0])
        {
            tokens.truncate(1);
        }
        cols.push(leaf(
            &format!("{xml}{}", suffix(columnar)),
            tokens.join(" "),
        ));
    }
    if let Some(c) = rows[0].remove("correlations") {
        cols.push(unpack_corr(c)?);
    }
    for m in rows {
        empty(m)?;
    }
    Ok(group(&label, cols))
}

fn matrix(c: &Column) -> Result<V> {
    let mut columns = vec![];
    for col in &c.children {
        let mut cells = vec![];
        for cell in &col.children {
            let [values, units] = cell.children.as_slice() else {
                return Err(Error::Invalid("covariance"));
            };
            let units = units.value.split_ascii_whitespace().collect::<Vec<_>>();
            for (i, s) in values.value.split_ascii_whitespace().enumerate() {
                let unit = units
                    .get(if units.len() == 1 { 0 } else { i })
                    .ok_or(Error::Invalid("covariance unit"))?;
                cells.push(map([("value", numeric(s)?), ("unit", text(unit))]));
            }
        }
        columns.push(V::Array(cells));
    }
    Ok(V::Array(columns))
}
fn restore_matrix(v: V, compact: bool) -> Result<Column> {
    let ext = suffix(compact);
    let mut columns = vec![];
    for column in array(v)? {
        let mut cells = vec![];
        let mut values = vec![];
        let mut units = vec![];
        for cell in array(column)? {
            let mut m = fields(cell)?;
            let value = lexical(take(&mut m, "value")?)?;
            let unit = kind(&mut m, "unit")?;
            empty(m)?;
            if compact {
                values.push(value);
                units.push(unit);
            } else {
                cells.push(group(
                    "covariance",
                    vec![leaf("value", value), leaf("unit", unit)],
                ));
            }
        }
        if compact {
            if units.iter().all(|u| u == &units[0]) {
                units.truncate(1);
            }
            cells.push(group(
                "covarianceXMLList",
                vec![
                    leaf("valueXMLList", values.join(" ")),
                    leaf("unitXMLList", units.join(" ")),
                ],
            ));
        }
        columns.push(group(&format!("column{ext}"), cells));
    }
    Ok(group(&format!("covarianceMatrix{ext}"), columns))
}
