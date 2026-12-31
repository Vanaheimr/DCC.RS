//! D-SI exchange for covariance matrices and calibration columns.
use super::*;
use crate::{
    gum::{DccGum, MAX_DIMENSION},
    reading::units,
    Decimal, Distribution, Measurement as Reading, Uncertainty as Mu,
};

impl Matrix {
    /// Read a standalone structured or XMLList covariance fragment.
    pub fn parse(xml: &str) -> Result<Self> {
        let doc = crate::certificate::document(xml, Limits::default())?;
        let root = doc.root_element();
        let compact = root.has_tag_name((crate::reading::SI, "covarianceMatrixXMLList"));
        if !compact && !root.has_tag_name((crate::reading::SI, "covarianceMatrix")) {
            return Err(Error::Invalid("covariance root"));
        }
        Self::read(root, compact)
    }
    /// Serialize in the original matrix format.
    pub fn to_xml(&self) -> String {
        let mut out = String::new();
        self.write(&mut out);
        out
    }
    /// Whether this matrix uses the compact D-SI encoding.
    pub fn is_compact(&self) -> bool {
        self.compact
    }
    /// Construct a square matrix from column-major values and coordinate products.
    pub fn new(values: &[Vec<Decimal>], units: &[Vec<String>], compact: bool) -> Result<Self> {
        let n = values.len();
        if !(1..=MAX_DIMENSION).contains(&n)
            || units.len() != n
            || values.iter().any(|c| c.len() != n)
            || units.iter().any(|c| c.len() != n)
        {
            return Err(Error::Invalid("covariance dimensions"));
        }
        let mut columns = Vec::new();
        for (v, u) in values.iter().zip(units) {
            let mut cells = Vec::new();
            for (xs, us) in v
                .chunks(if compact { n } else { 1 })
                .zip(u.chunks(if compact { n } else { 1 }))
            {
                cells.push(Covariance {
                    values: Column::list(
                        if compact { "valueXMLList" } else { "value" },
                        xs.iter()
                            .map(|x| x.to_string().parse())
                            .collect::<Result<_>>()?,
                    ),
                    units: Column::list(
                        if compact { "unitXMLList" } else { "unit" },
                        us.iter().map(|x| x.parse()).collect::<Result<_>>()?,
                    ),
                })
            }
            columns.push(cells);
        }
        Ok(Self { compact, columns })
    }
    /// Convert to a GUM model with validated covariance units and PSD check.
    pub fn gum(&self) -> Result<DccGum> {
        let n = self.columns.len();
        if !(1..=MAX_DIMENSION).contains(&n) {
            return Err(Error::Invalid("covariance dimensions"));
        }
        let mut values = Vec::new();
        let mut units = Vec::new();
        for j in 0..n {
            let mut v = Vec::new();
            let mut u = Vec::new();
            for i in 0..n {
                let (x, unit) = self
                    .get(i, j)
                    .ok_or(Error::Invalid("short covariance column"))?;
                v.push(finite(x)?);
                u.push(unit.as_str().to_owned());
            }
            if self.get(n, j).is_some() {
                return Err(Error::Invalid("long covariance column"));
            }
            values.push(v);
            units.push(u);
        }
        DccGum::from_covariance_with_units(&values, &units)
    }
}
fn finite(x: &Number) -> Result<Decimal> {
    x.decimal()
        .cloned()
        .ok_or(Error::Invalid("non-finite measurement"))
}
fn reading(point: Option<Point<'_>>, i: usize, n: usize) -> Result<Reading> {
    let p = point.ok_or(Error::Invalid("missing reading"))?;
    let (unit, prefix) = units::parse(p.unit.as_str())?;
    if p.joint.is_some() {
        return Err(Error::Unsupported("joint calibration uncertainty"));
    }
    let mu = if let Some(mu) = p.uncertainty {
        let at = |xs: &Numbers| -> Result<Decimal> {
            finite(xs.at(i, n).ok_or(Error::Invalid("uncertainty column"))?)
        };
        let (u, k, prob) = match &mu.estimate {
            Estimate::Standard(u) => (at(u)?, None, None),
            Estimate::Expanded(u, k, prob) => {
                let prob = prob.at(i, n).ok_or(Error::Invalid("probability column"))?;
                (
                    at(u)?,
                    Some(at(k)?),
                    if prob.is_nan() {
                        None
                    } else {
                        Some(finite(prob)?)
                    },
                )
            }
            _ => return Err(Error::Unsupported("calibration uncertainty")),
        };
        let params = &mu.parameters;
        if params.first.is_some() || params.second.is_some() || params.correlations.is_some() {
            return Err(Error::Unsupported("calibration metadata"));
        }
        let dist = match &params.distribution {
            None => None,
            Some(xs) => Some(match xs.at(i, n).map(String::as_str) {
                Some("normal") => Distribution::Normal,
                Some("rectangular") => Distribution::Rectangular,
                Some("triangular") => Distribution::Triangular,
                _ => return Err(Error::Unsupported("calibration distribution")),
            }),
        };
        Some(Mu::new(
            u,
            k,
            prob,
            dist,
            params.degrees.as_ref().map(at).transpose()?,
        )?)
    } else {
        None
    };
    Ok(Reading::new(finite(p.first)?, unit, prefix, mu)?)
}

fn uncertainty(xs: &[Reading], compact: bool) -> Result<Option<Uncertainty>> {
    if xs.iter().all(|x| x.uncertainty().is_none()) {
        return Ok(None);
    }
    let values = xs
        .iter()
        .map(|x| {
            x.uncertainty()
                .ok_or(Error::Invalid("partial uncertainty column"))
        })
        .collect::<Result<Vec<_>>>()?;
    let name = |s: &str| {
        if compact {
            format!("{s}XMLList")
        } else {
            s.to_owned()
        }
    };
    let column = |key: &str, f: fn(&Mu) -> Option<&Decimal>| -> Result<Numbers> {
        let tokens = values
            .iter()
            .map(|x| {
                let value = f(x).map(|d| d.to_string()).unwrap_or_else(|| "NaN".into());
                Number::field(&value, key)
            })
            .collect::<Result<_>>()?;
        Ok(Column::list(&name(key), tokens))
    };
    let expanded = values[0].coverage_factor().is_some();
    if values
        .iter()
        .any(|u| u.coverage_factor().is_some() != expanded)
    {
        return Err(Error::Invalid("mixed uncertainty kinds"));
    }
    let (kind, estimate) = if expanded {
        (
            "expandedMU",
            Estimate::Expanded(
                column("valueExpandedMU", |x| Some(x.magnitude()))?,
                column("coverageFactor", Mu::coverage_factor)?,
                column("coverageProbability", Mu::coverage_probability)?,
            ),
        )
    } else {
        (
            "standardMU",
            Estimate::Standard(column("valueStandardMU", |x| Some(x.magnitude()))?),
        )
    };
    let mut parameters = Parameters::default();
    if values.iter().any(|x| x.distribution().is_some()) {
        let names = values
            .iter()
            .map(|x| {
                Ok(match x.distribution() {
                    Some(Distribution::Normal) => "normal",
                    Some(Distribution::Rectangular) => "rectangular",
                    Some(Distribution::Triangular) => "triangular",
                    _ => return Err(Error::Unsupported("calibration distribution")),
                }
                .to_owned())
            })
            .collect::<Result<_>>()?;
        parameters.distribution = Some(Column::list(&name("distribution"), names));
    }
    if values.iter().any(|x| x.degrees_of_freedom().is_some()) {
        if values.iter().any(|x| x.degrees_of_freedom().is_none()) {
            return Err(Error::Unsupported("partial degrees column"));
        }
        parameters.degrees = Some(column("degreesOfFreedom", Mu::degrees_of_freedom)?);
    }
    Ok(Some(Uncertainty {
        wrapper: Some(name("measurementUncertaintyUnivariate")),
        kind: name(kind),
        estimate,
        parameters,
    }))
}
impl Quantity {
    /// Read univariate calibration data without inferring any missing units.
    pub fn measurements(&self) -> Result<Vec<Reading>> {
        match self {
            Self::Measurement(m) if m.name() == "realListXMLList" => {
                let n = m.values.first().len();
                (0..n).map(|i| reading(m.point(i), i, n)).collect()
            }
            Self::Series(s) if self.name() == "realList" => {
                (0..s.rows.len()).map(|i| reading(s.row(i), 0, 1)).collect()
            }
            _ => Err(Error::Invalid("expected real list")),
        }
    }
    /// Export a real table. Use structured rows for heterogeneous uncertainties.
    pub fn from_measurements(xs: &[Reading], compact: bool) -> Result<Self> {
        if xs.is_empty() || xs.len() > Limits::default().readings {
            return Err(Error::Invalid("measurement count"));
        }
        let names = xs
            .iter()
            .map(|x| units::format(x.unit(), x.prefix()))
            .collect::<Result<Vec<_>>>()?;
        if compact {
            let mut q = Self::real_list(
                &xs.iter().map(|x| x.value().clone()).collect::<Vec<_>>(),
                &names.iter().map(String::as_str).collect::<Vec<_>>(),
            )?;
            if let Self::Measurement(m) = &mut q {
                m.uncertainty = uncertainty(xs, true)?
            }
            Ok(q)
        } else {
            Self::rows(
                xs.iter()
                    .zip(names)
                    .map(|(x, unit)| {
                        Self::real(
                            &x.value().to_string(),
                            &unit,
                            uncertainty(std::slice::from_ref(x), false)?,
                        )
                    })
                    .collect::<Result<_>>()?,
            )
        }
    }
}
