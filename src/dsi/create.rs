//! Native constructors for common measurements, independent of XML input.
use super::{
    Bound, Column, ConstantInfo, Measurement, Metadata, Parameters, Quantity, Series, Uncertainty,
    Values,
};
use crate::{Error, Result};
use std::ops::Bound as Endpoint;

impl Quantity {
    fn scalar(name: &str, values: Values, unit: &str) -> Result<Measurement> {
        Ok(Measurement {
            name: name.into(),
            values,
            metadata: Metadata {
                unit: Some(Column::single("unit", unit.parse()?)),
                ..Metadata::default()
            },
            uncertainty: None,
            joint: None,
            constant: None,
        })
    }

    /// Construct a real measurement, optionally with a univariate uncertainty.
    pub fn real(value: &str, unit: &str, uncertainty: Option<Uncertainty>) -> Result<Self> {
        let mut m = Self::scalar(
            "real",
            Values::Real(Column::single("value", value.parse()?)),
            unit,
        )?;
        if let Some(u) = &uncertainty {
            if u.wrapper() != Some("measurementUncertaintyUnivariate")
                && !matches!(u.kind(), "expandedUnc" | "coverageInterval")
            {
                return Err(Error::Invalid("expected a scalar univariate uncertainty"));
            }
        }
        m.uncertainty = uncertainty;
        Ok(Self::Measurement(Box::new(m)))
    }

    /// Construct a constant, optionally with standard uncertainty.
    pub fn constant(value: &str, unit: &str, standard: Option<&str>) -> Result<Self> {
        let mut m = Self::scalar(
            "constant",
            Values::Constant(Column::single("value", value.parse()?)),
            unit,
        )?;
        m.constant = Some(ConstantInfo {
            standard: standard
                .map(|s| super::Number::field(s, "valueStandardMU"))
                .transpose()?
                .map(|n| Column::single("valueStandardMU", n)),
            legacy: None,
            parameters: Parameters::default(),
        });
        Ok(Self::Measurement(Box::new(m)))
    }

    /// Construct a complex measurement from real and imaginary parts.
    pub fn cartesian(real: &str, imaginary: &str, unit: &str) -> Result<Self> {
        let values = Values::Cartesian(
            Column::single("valueReal", real.parse()?),
            Column::single("valueImag", imaginary.parse()?),
        );
        Ok(Self::Measurement(Box::new(Self::scalar(
            "complex", values, unit,
        )?)))
    }

    /// Construct a complex measurement with explicit magnitude and phase units.
    pub fn polar(magnitude: &str, phase: &str, unit: &str, angle: &str) -> Result<Self> {
        let values = Values::Polar(
            Column::single("valueMagnitude", magnitude.parse()?),
            Column::single("valuePhase", phase.parse()?),
        );
        let mut m = Self::scalar("complex", values, unit)?;
        m.metadata.phase = Some(Column::single("unitPhase", angle.parse()?));
        Ok(Self::Measurement(Box::new(m)))
    }

    /// Create a real interval. D-SI requires both endpoint values.
    pub fn interval(lower: Endpoint<&str>, upper: Endpoint<&str>, unit: &str) -> Result<Self> {
        fn endpoint(
            bound: Endpoint<&str>,
            closed: &'static str,
            open: &'static str,
        ) -> Result<Bound> {
            let (name, value) = match bound {
                Endpoint::Included(v) => (closed, v),
                Endpoint::Excluded(v) => (open, v),
                Endpoint::Unbounded => return Err(Error::Invalid("unbounded interval")),
            };
            Ok(Bound {
                values: Column::single(name, value.parse()?),
            })
        }
        let values = Values::Interval(
            endpoint(lower, "valueLowerBoundIncluded", "valueLowerBoundExcluded")?,
            endpoint(upper, "valueUpperBoundIncluded", "valueUpperBoundExcluded")?,
        );
        Ok(Self::Measurement(Box::new(Self::scalar(
            "realInterval",
            values,
            unit,
        )?)))
    }

    /// Group nonempty real or complex rows. Wrap this series in a list or hybrid for a DCC result.
    pub fn rows(items: Vec<Self>) -> Result<Self> {
        let name = match items.first().map(Self::name) {
            Some("real") => "realList",
            Some("complex") => "complexList",
            _ => return Err(Error::Invalid("expected real or complex rows")),
        };
        let mut rows = Vec::with_capacity(items.len());
        for item in items {
            match item {
                Self::Measurement(m)
                    if (name == "realList" && m.name == "real")
                        || (name == "complexList" && m.name == "complex") =>
                {
                    rows.push(*m)
                }
                _ => return Err(Error::Invalid("inconsistent row kind")),
            }
        }
        Ok(Self::Series(Box::new(Series {
            name: name.into(),
            rows,
            defaults: Metadata::default(),
            legacy_digits: None,
            shared: None,
            legacy: None,
            joint: None,
        })))
    }
}
