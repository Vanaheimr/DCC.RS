//! Conversion of empirical statistics to the ordinary D-SI uncertainty choices.
use super::*;
use crate::{
    monte_carlo::{scale_of, scaled, Joint, Region, Scalar},
    Decimal,
};

fn numbers(name: &str, values: &[Decimal]) -> Result<Numbers> {
    Ok(Column::list(
        name,
        values
            .iter()
            .map(|x| Number::field(&x.to_string(), name))
            .collect::<Result<_>>()?,
    ))
}
fn number(name: &str, value: &Decimal) -> Result<Numbers> {
    numbers(name, std::slice::from_ref(value))
}

impl Scalar {
    /// Represent the estimate and empirical interval without inferring a distribution.
    pub fn to_dsi(&self, unit: &str) -> Result<Quantity> {
        let uncertainty =
            Uncertainty::coverage_interval(&self.u, &self.lower, &self.upper, &self.probability)?;
        Quantity::real(&self.estimate.to_string(), unit, Some(uncertainty))
    }
}
impl Uncertainty {
    /// Empirical scalar interval with an explicit standard uncertainty and probability.
    pub fn coverage_interval(
        u: &Decimal,
        lower: &Decimal,
        upper: &Decimal,
        probability: &Decimal,
    ) -> Result<Self> {
        if u.is_negative()
            || lower.compare_quantity(upper).is_gt()
            || !probability.is_positive()
            || probability.compare_quantity(&Decimal::from_int(1)?).is_gt()
        {
            return Err(Error::Invalid("coverage interval"));
        }
        Ok(Self {
            wrapper: Some("measurementUncertaintyUnivariate".into()),
            kind: "coverageIntervalMU".into(),
            estimate: Estimate::Interval(
                number("valueStandardMU", u)?,
                number("intervalMin", lower)?,
                number("intervalMax", upper)?,
                number("coverageProbability", probability)?,
            ),
            parameters: Parameters::default(),
        })
    }
    /// Set an explicit distribution for a univariate uncertainty.
    pub fn with_distribution(mut self, name: &str) -> Result<Self> {
        if name.trim().is_empty()
            || name.chars().any(char::is_control)
            || self.wrapper() != Some("measurementUncertaintyUnivariate")
        {
            return Err(Error::Invalid("univariate distribution"));
        }
        self.parameters.distribution = Some(Column::single("distribution", name.to_owned()));
        Ok(self)
    }
}
impl Quantity {
    /// Create a compact list of real observations with shared or individual units.
    pub fn real_list(values: &[Decimal], units: &[&str]) -> Result<Self> {
        if values.is_empty() || !(units.len() == 1 || units.len() == values.len()) {
            return Err(Error::Invalid("sample list dimensions"));
        }
        Ok(Self::Measurement(Box::new(Measurement {
            name: "realListXMLList".into(),
            values: Values::Real(numbers("valueXMLList", values)?),
            metadata: Metadata {
                unit: Some(Column::list(
                    "unitXMLList",
                    units.iter().map(|s| s.parse()).collect::<Result<_>>()?,
                )),
                ..Metadata::default()
            },
            uncertainty: None,
            joint: None,
            constant: None,
        })))
    }
}
fn product(a: &str, b: &str) -> Result<Unit> {
    match (a, b) {
        ("\\one", v) | (v, "\\one") => v.parse(),
        _ if a == b => format!("{a}\\tothe{{2}}").parse(),
        _ => format!("{a}{b}").parse(),
    }
}
impl Joint {
    /// Export a compact or structured real list with covariance, factor and probability.
    /// Each axis uses a simple coordinate unit. The D-SI factor must be at least one.
    pub fn to_dsi(&self, units: &[&str], compact: bool) -> Result<Quantity> {
        let d = units.len();
        if !(2..=crate::gum::MAX_DIMENSION).contains(&d)
            || self.estimates.len() != d
            || self.covariance.len() != d
            || self.covariance.iter().any(|r| r.len() != d)
            || self.k.compare_quantity(&Decimal::from_int(1)?).is_lt()
        {
            return Err(Error::Invalid("D-SI region dimensions or coverage factor"));
        }
        for &u in units {
            if u != "\\one" {
                let f = u.parse::<Unit>()?.factors()?;
                if f.len() != 1 || f[0].power != 1 || u.contains('{') {
                    return Err(Error::Invalid("simple coordinate unit required"));
                }
            }
        }
        let scale = scale_of(self.covariance.iter().flatten())?;
        let matrix = self
            .covariance
            .iter()
            .map(|r| r.iter().map(|x| scaled(x, scale)).collect())
            .collect::<Result<Vec<_>>>()?;
        crate::gum::validate(&matrix)?;
        let mut columns = Vec::new();
        for (row, &a) in self.covariance.iter().zip(units) {
            let mut cells = Vec::new();
            if compact {
                cells.push(Covariance {
                    values: numbers("valueXMLList", row)?,
                    units: Column::list(
                        "unitXMLList",
                        units.iter().map(|b| product(a, b)).collect::<Result<_>>()?,
                    ),
                });
            } else {
                for (x, &b) in row.iter().zip(units) {
                    cells.push(Covariance {
                        values: number("value", x)?,
                        units: Column::single("unit", product(a, b)?),
                    });
                }
            }
            columns.push(cells);
        }
        let suffix = if compact { "XMLList" } else { "" };
        let m = Matrix { compact, columns };
        let k = number(&format!("coverageFactor{suffix}"), &self.k)?;
        let p = number(&format!("coverageProbability{suffix}"), &self.probability)?;
        let (kind, estimate) = match self.region {
            Region::Ellipsoidal => ("ellipsoidalRegionMU", Estimate::Ellipsoidal(m, k, p)),
            Region::Rectangular => ("rectangularRegionMU", Estimate::Rectangular(m, k, p)),
        };
        let mu = Uncertainty {
            wrapper: Some(format!("measurementUncertaintyMultivariate{suffix}")),
            kind: format!("{kind}{suffix}"),
            estimate,
            parameters: Parameters::default(),
        };
        let mut q = if compact {
            Quantity::real_list(&self.estimates, units)?
        } else {
            Quantity::rows(
                self.estimates
                    .iter()
                    .zip(units)
                    .map(|(x, u)| Quantity::real(&x.to_string(), u, None))
                    .collect::<Result<_>>()?,
            )?
        };
        match &mut q {
            Quantity::Measurement(list) => list.joint = Some(mu),
            Quantity::Series(list) => list.joint = Some(mu),
            _ => unreachable!(),
        }
        Ok(q)
    }
}
