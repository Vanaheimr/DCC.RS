//! Univariate uncertainties, dependencies, correlation and covariance data.
use super::{
    xml::{element, Fields, WriteXml},
    Column, Number, Unit,
};
use crate::{Error, Result};
use roxmltree::Node;

type Numbers = Column<Number>;
type Strings = Column<String>;

/// Coefficients and the quantity IDs in the same order.
#[derive(Clone, Debug)]
pub struct Correlations {
    /// Coefficients in [-1,1] or NaN.
    pub coefficients: Numbers,
    /// Corresponding identifiers.
    pub ids: Strings,
}

/// Optional distribution information, including both independent parameter columns.
#[derive(Clone, Debug, Default)]
pub struct Parameters {
    /// Distribution names, including nonstandard names.
    pub distribution: Option<Strings>,
    /// First distribution parameter.
    pub first: Option<Numbers>,
    /// Second distribution parameter.
    pub second: Option<Numbers>,
    /// Degrees of freedom, including NaN and INF.
    pub degrees: Option<Numbers>,
    /// Correlations with other quantities.
    pub correlations: Option<Correlations>,
}

impl Parameters {
    pub(super) fn read(
        f: &mut Fields<'_, '_>,
        rows: usize,
        legacy: bool,
        region: bool,
        compact: bool,
    ) -> Result<Self> {
        let distribution = f.optional("distribution")?;
        let mut p = Self {
            distribution,
            ..Self::default()
        };
        if let Some(d) = &p.distribution {
            d.check(rows)?;
        }
        if !legacy {
            if !region {
                p.first = f.optional("distrParameter1")?;
                p.second = f.optional("distrParameter2")?;
            }
            p.degrees = f.optional("degreesOfFreedom")?;
            for col in [&p.first, &p.second, &p.degrees].into_iter().flatten() {
                col.check(rows)?;
            }
            if !region && !compact && f.peek() == "correlations" {
                let mut c = Fields::new(f.take()?)?;
                if c.peek() != "valueCorrelation" {
                    return Err(Error::Invalid("correlations"));
                }
                let coefficients = c.column(true)?;
                if c.peek() != "correlatedQuantityID" {
                    return Err(Error::Invalid("correlation IDs"));
                }
                let ids = c.column(true)?;
                c.finish()?;
                if coefficients.values().len() != ids.values().len() {
                    return Err(Error::Invalid("correlation length"));
                }
                p.correlations = Some(Correlations { coefficients, ids });
            }
        }
        Ok(p)
    }
}
impl WriteXml for Parameters {
    fn write(&self, out: &mut String) {
        self.distribution.write(out);
        self.first.write(out);
        self.second.write(out);
        self.degrees.write(out);
        if let Some(c) = &self.correlations {
            element(out, "correlations", |out| {
                c.coefficients.write(out);
                c.ids.write(out)
            });
        }
    }
}

/// Contributions to a single dependent output.
#[derive(Clone, Debug)]
pub struct Dependencies {
    /// Optional standard uncertainty.
    pub standard: Option<Numbers>,
    /// Labels of the contributing quantities.
    pub labels: Option<Strings>,
    /// Source IDs.
    pub inputs: Strings,
    /// Signed uncertainty contributions.
    pub contributions: Numbers,
    /// Effective degrees of freedom.
    pub degrees: Option<Numbers>,
}
impl Dependencies {
    fn read(node: Node<'_, '_>) -> Result<Self> {
        let mut f = Fields::new(node)?;
        let standard = f.optional("valueStandardMU")?;
        let labels = if f.peek() == "label" {
            Some(f.column(true)?)
        } else {
            None
        };
        if f.peek() != "inputQuantityID" {
            return Err(Error::Invalid("input quantity IDs"));
        }
        let inputs = f.column(true)?;
        if f.peek() != "valueContributionMU" {
            return Err(Error::Invalid("contributions"));
        }
        let contributions = f.column(true)?;
        let degrees = f.optional("effectiveDegreesOfFreedom")?;
        f.finish()?;
        let count = inputs.values().len();
        if contributions.values().len() != count
            || labels.as_ref().is_some_and(|l| l.values().len() != count)
        {
            return Err(Error::Invalid("dependency length"));
        }
        Ok(Self {
            standard,
            labels,
            inputs,
            contributions,
            degrees,
        })
    }
}
impl WriteXml for Dependencies {
    fn write(&self, out: &mut String) {
        element(out, "dependenciesMU", |out| {
            self.standard.write(out);
            self.labels.write(out);
            self.inputs.write(out);
            self.contributions.write(out);
            self.degrees.write(out);
        });
    }
}

/// An ordinary covariance cell or a compact group of cells in a column.
#[derive(Clone, Debug)]
pub struct Covariance {
    /// Signed values, in row order.
    pub values: Numbers,
    /// Shared or per-value unit expressions.
    pub units: Column<Unit>,
}

/// Covariance data in the D-SI column-major order.
#[derive(Clone, Debug)]
pub struct Matrix {
    pub(super) compact: bool,
    /// Each column preserves the source grouping of covariance cells.
    pub columns: Vec<Vec<Covariance>>,
}
impl Matrix {
    /// Resolve a row and column, including a shared covariance unit.
    pub fn get(&self, mut row: usize, col: usize) -> Option<(&Number, &Unit)> {
        for cell in self.columns.get(col)? {
            let n = cell.values.values().len();
            if row < n {
                return Some((&cell.values.values()[row], cell.units.at(row, n)?));
            }
            row -= n;
        }
        None
    }
    pub(super) fn read(node: Node<'_, '_>, compact: bool) -> Result<Self> {
        let mut fields = Fields::new(node)?;
        let mut columns = Vec::new();
        while fields.matches("column") {
            let mut column = Fields::new(fields.take()?)?;
            let mut cells = Vec::new();
            while column.matches("covariance") {
                let mut pair = Fields::new(column.take()?)?;
                let values = pair.required("value")?;
                let units = pair.required("unit")?;
                units.check(values.values().len())?;
                pair.finish()?;
                cells.push(Covariance { values, units });
            }
            column.finish()?;
            if cells.is_empty() {
                return Err(Error::Invalid("empty covariance column"));
            }
            columns.push(cells);
        }
        fields.finish()?;
        if columns.is_empty() {
            return Err(Error::Invalid("empty covariance matrix"));
        }
        Ok(Self { compact, columns })
    }
}
impl WriteXml for Matrix {
    fn write(&self, out: &mut String) {
        let (matrix, col, cell) = if self.compact {
            (
                "covarianceMatrixXMLList",
                "columnXMLList",
                "covarianceXMLList",
            )
        } else {
            ("covarianceMatrix", "column", "covariance")
        };
        element(out, matrix, |out| {
            for column in &self.columns {
                element(out, col, |out| {
                    for c in column {
                        element(out, cell, |out| {
                            c.values.write(out);
                            c.units.write(out)
                        });
                    }
                });
            }
        });
    }
}

/// The payload of a D-SI uncertainty choice.
#[derive(Clone, Debug)]
pub enum Estimate {
    /// Standard uncertainty.
    Standard(Numbers),
    /// Expanded uncertainty, coverage factor and probability.
    Expanded(Numbers, Numbers, Numbers),
    /// Standard uncertainty, lower bound, upper bound and probability.
    Interval(Numbers, Numbers, Numbers, Numbers),
    /// An ellipsoidal region with covariance, coverage factor and probability.
    Ellipsoidal(Matrix, Numbers, Numbers),
    /// A rectangular region with covariance, coverage factor and probability.
    Rectangular(Matrix, Numbers, Numbers),
    /// One or more vectors of signed input contributions.
    Dependencies(Vec<Dependencies>),
    /// The optional choice of the historic listBivariateUnc wrapper was empty.
    Empty,
}

/// A univariate, bivariate or multivariate uncertainty. Retains the exact D-SI spelling.
#[derive(Clone, Debug)]
pub struct Uncertainty {
    pub(super) wrapper: Option<String>,
    pub(super) kind: String,
    /// The selected model.
    pub estimate: Estimate,
    /// Distribution, degrees of freedom and optional correlations.
    pub parameters: Parameters,
}

impl Uncertainty {
    /// Build a scalar standard uncertainty without implicit distribution assumptions.
    pub fn standard(value: &str) -> Result<Self> {
        Ok(Self {
            wrapper: Some("measurementUncertaintyUnivariate".into()),
            kind: "standardMU".into(),
            estimate: Estimate::Standard(Column::single(
                "valueStandardMU",
                Number::field(value, "valueStandardMU")?,
            )),
            parameters: Parameters::default(),
        })
    }

    /// Build a scalar expanded uncertainty from exact U, k and p tokens.
    pub fn expanded(magnitude: &str, factor: &str, probability: &str) -> Result<Self> {
        let number = |name, value: &str| -> Result<Numbers> {
            Ok(Column::single(name, Number::field(value, name)?))
        };
        Ok(Self {
            wrapper: Some("measurementUncertaintyUnivariate".into()),
            kind: "expandedMU".into(),
            estimate: Estimate::Expanded(
                number("valueExpandedMU", magnitude)?,
                number("coverageFactor", factor)?,
                number("coverageProbability", probability)?,
            ),
            parameters: Parameters::default(),
        })
    }
    /// D-SI variant name, e.g. expandedMUXMLList.
    pub fn kind(&self) -> &str {
        &self.kind
    }
    /// Enclosing choice name, if present.
    pub fn wrapper(&self) -> Option<&str> {
        self.wrapper.as_deref()
    }

    pub(super) fn optional(
        f: &mut Fields<'_, '_>,
        allowed: &[&str],
        rows: usize,
    ) -> Result<Option<Self>> {
        if !allowed.contains(&f.peek()) {
            return Ok(None);
        }
        let node = f.take()?;
        let outer = node.tag_name().name();
        let wrapper = outer.starts_with("measurement") || outer.starts_with("list");
        let body = if wrapper {
            let mut fields = Fields::new(node)?;
            if outer == "listBivariateUnc" && fields.peek().is_empty() {
                return Ok(Some(Self {
                    wrapper: None,
                    kind: outer.into(),
                    estimate: Estimate::Empty,
                    parameters: Parameters::default(),
                }));
            }
            let child = fields.take()?;
            fields.finish()?;
            child
        } else {
            node
        };
        let kind = body.tag_name().name();
        let valid = match outer {
            "measurementUncertaintyUnivariate" | "measurementUncertaintyUnivaraite" => matches!(
                kind,
                "standardMU" | "expandedMU" | "coverageIntervalMU" | "dependenciesMU"
            ),
            "listMeasurementUncertaintyUnivariate" => matches!(
                kind,
                "standardMU"
                    | "expandedMU"
                    | "coverageIntervalMU"
                    | "dependenciesMU"
                    | "expandedUnc"
                    | "coverageInterval"
            ),
            "listUnivariateUnc" => matches!(kind, "expandedUnc" | "coverageInterval"),
            "measurementUncertaintyUnivariateXMLList" => matches!(
                kind,
                "standardMUXMLList"
                    | "expandedMUXMLList"
                    | "coverageIntervalMUXMLList"
                    | "dependenciesMUXMLList"
            ),
            "measurementUncertaintyBivariate" | "listMeasurementUncertaintyBivariate" => matches!(
                kind,
                "ellipsoidalRegionMU" | "rectangularRegionMU" | "bivariateDependenciesMU"
            ),
            "measurementUncertaintyBivariateXMLList" => matches!(
                kind,
                "ellipsoidalRegionMUXMLList"
                    | "rectangularRegionMUXMLList"
                    | "bivariateDependenciesMUXMLList"
            ),
            "listBivariateUnc" => matches!(kind, "ellipsoidalRegion" | "rectangularRegion"),
            "measurementUncertaintyMultivariate" => {
                matches!(kind, "ellipsoidalRegionMU" | "rectangularRegionMU")
            }
            "measurementUncertaintyMultivariateXMLList" => matches!(
                kind,
                "ellipsoidalRegionMUXMLList"
                    | "rectangularRegionMUXMLList"
                    | "multiDependenciesMUXMLList"
            ),
            _ => !wrapper,
        };
        if !valid {
            return Err(Error::Invalid("uncertainty choice"));
        }
        let mut p = Parameters::default();
        let model = kind.trim_end_matches("XMLList");
        let estimate = if model.ends_with("DependenciesMU") || model == "dependenciesMU" {
            let mut entries = Vec::new();
            if kind == "dependenciesMU" {
                entries.push(Dependencies::read(body)?);
            } else {
                let mut fields = Fields::new(body)?;
                while fields.peek() == "dependenciesMU" {
                    entries.push(Dependencies::read(fields.take()?)?);
                }
                fields.finish()?;
                if entries.is_empty() {
                    return Err(Error::Invalid("empty dependencies"));
                }
            }
            Estimate::Dependencies(entries)
        } else {
            let legacy = !model.ends_with("MU");
            // Deprecated *RegionXMLList elements contain an ordinary matrix and scalar fields.
            let region = model.contains("Region");
            let mut fields = Fields::new(body)?;
            if region && legacy {
                fields.scalar();
            }
            let compact = kind.ends_with("XMLList") && !(region && legacy);
            let mut required = |name| -> Result<Numbers> {
                let col = fields.required(name)?;
                col.check(rows)?;
                Ok(col)
            };
            let estimate = match model {
                "standardMU" => Estimate::Standard(required("valueStandardMU")?),
                "expandedMU" | "expandedUnc" => Estimate::Expanded(
                    required(if legacy {
                        "uncertainty"
                    } else {
                        "valueExpandedMU"
                    })?,
                    required("coverageFactor")?,
                    required("coverageProbability")?,
                ),
                "coverageIntervalMU" | "coverageInterval" => Estimate::Interval(
                    required(if legacy {
                        "standardUnc"
                    } else {
                        "valueStandardMU"
                    })?,
                    required("intervalMin")?,
                    required("intervalMax")?,
                    required("coverageProbability")?,
                ),
                "ellipsoidalRegion"
                | "ellipsoidalRegionMU"
                | "rectangularRegion"
                | "rectangularRegionMU" => {
                    if !fields.matches("covarianceMatrix") {
                        return Err(Error::Invalid("covariance matrix"));
                    }
                    let m = Matrix::read(fields.take()?, compact)?;
                    let k = fields.required("coverageFactor")?;
                    let prob = fields.required("coverageProbability")?;
                    k.check(rows)?;
                    prob.check(rows)?;
                    if model.starts_with("ellipsoidal") {
                        Estimate::Ellipsoidal(m, k, prob)
                    } else {
                        Estimate::Rectangular(m, k, prob)
                    }
                }
                _ => return Err(Error::Invalid("uncertainty variant")),
            };
            p = Parameters::read(&mut fields, rows, legacy, region, compact)?;
            fields.finish()?;
            estimate
        };
        Ok(Some(Self {
            wrapper: wrapper.then(|| outer.to_owned()),
            kind: kind.into(),
            estimate,
            parameters: p,
        }))
    }
}

impl WriteXml for Uncertainty {
    fn write(&self, out: &mut String) {
        let write = |out: &mut String| {
            if self.kind == "dependenciesMU" {
                if let Estimate::Dependencies(d) = &self.estimate {
                    d.write(out);
                }
                return;
            }
            element(out, &self.kind, |out| {
                match &self.estimate {
                    Estimate::Standard(v) => v.write(out),
                    Estimate::Expanded(v, k, p) => {
                        v.write(out);
                        k.write(out);
                        p.write(out);
                    }
                    Estimate::Interval(v, a, b, p) => {
                        v.write(out);
                        a.write(out);
                        b.write(out);
                        p.write(out);
                    }
                    Estimate::Rectangular(m, k, p) | Estimate::Ellipsoidal(m, k, p) => {
                        m.write(out);
                        k.write(out);
                        p.write(out);
                    }
                    Estimate::Dependencies(d) => d.write(out),
                    Estimate::Empty => {}
                }
                self.parameters.write(out);
            })
        };
        if let Some(name) = &self.wrapper {
            element(out, name, write)
        } else {
            write(out)
        }
    }
}
