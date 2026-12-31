//! D-SI 2.3.0 quantities. The typed model distinguishes shared defaults,
//! explicit row overrides and compact XML list columns.
mod create;
mod simulation;
mod tables;
mod uncertainty;
mod value;
mod xml;
use crate::{Error, Limits, Result};
use roxmltree::Node;
pub use uncertainty::{
    Correlations, Covariance, Dependencies, Estimate, Matrix, Parameters, Uncertainty,
};
pub use value::{Factor, Number, Unit};
pub use xml::Column;
use xml::{element, Fields, WriteXml};

type Numbers = Column<Number>;
pub(crate) fn scalar_number(column: &Column<Number>) -> Result<&crate::Decimal> {
    match column.values() {
        [v] => v
            .decimal()
            .ok_or(Error::Invalid("finite uncertainty parameter")),
        _ => Err(Error::Invalid("scalar parameter")),
    }
}
pub(crate) fn scalar_reading(q: &Quantity) -> Result<(&crate::Decimal, &str, &Uncertainty)> {
    let Quantity::Measurement(m) = q else {
        return Err(Error::Invalid("scalar reading"));
    };
    if m.name() != "real" {
        return Err(Error::Invalid("real reading"));
    }
    let p = m.point(0).ok_or(Error::Invalid("reading metadata"))?;
    Ok((
        p.first.decimal().ok_or(Error::Invalid("finite reading"))?,
        p.unit.as_str(),
        p.uncertainty.ok_or(Error::Invalid("missing uncertainty"))?,
    ))
}
type Strings = Column<String>;

/// Values of one scalar, one list row or a complete compact table.
#[derive(Clone, Debug)]
pub enum Values {
    /// Real measurement values.
    Real(Numbers),
    /// Real and imaginary components.
    Cartesian(Numbers, Numbers),
    /// Magnitudes and phase angles.
    Polar(Numbers, Numbers),
    /// Lower and upper bounds, each preserving its own inclusion rule.
    Interval(Bound, Bound),
    /// Constant value.
    Constant(Numbers),
}
impl Values {
    /// First numeric column, including the lower bound of an interval.
    pub fn first(&self) -> &[Number] {
        match self {
            Self::Real(v) | Self::Constant(v) | Self::Cartesian(v, _) | Self::Polar(v, _) => {
                v.values()
            }
            Self::Interval(v, _) => v.values.values(),
        }
    }
    /// Second numeric column if the representation has two components.
    pub fn second(&self) -> Option<&[Number]> {
        match self {
            Self::Cartesian(_, v) | Self::Polar(_, v) => Some(v.values()),
            Self::Interval(_, v) => Some(v.values.values()),
            _ => None,
        }
    }
}

/// One included or excluded interval boundary.
#[derive(Clone, Debug)]
pub struct Bound {
    /// Values of the boundary.
    pub values: Numbers,
}
impl Bound {
    /// True for a closed endpoint.
    pub fn included(&self) -> bool {
        self.values.name().contains("Included")
    }
}

/// Metadata for a quantity, row or compact series. Identifiers preserve QUDT/SIDF selection.
#[derive(Clone, Debug, Default)]
pub struct Metadata {
    /// Unique IDs, including the two component IDs of complex quantities.
    pub ids: Option<Strings>,
    /// Human-readable labels.
    pub label: Option<Strings>,
    /// Quantity kind reference.
    pub kind: Option<Strings>,
    /// Unit of the value or first component.
    pub unit: Option<Column<Unit>>,
    /// Phase angle unit.
    pub phase: Option<Column<Unit>>,
    /// Unit PID.
    pub unit_pid: Option<Strings>,
    /// Phase unit PID.
    pub phase_pid: Option<Strings>,
    /// Integer significant digit declaration.
    pub digits: Option<Strings>,
    /// Timestamp literals.
    pub time: Option<Strings>,
}

impl Metadata {
    fn check(&self, n: usize) -> Result<()> {
        for c in [
            &self.label,
            &self.kind,
            &self.time,
            &self.unit_pid,
            &self.phase_pid,
            &self.digits,
        ]
        .into_iter()
        .flatten()
        {
            c.check(n)?;
        }
        for u in [&self.unit, &self.phase].into_iter().flatten() {
            u.check(n)?;
        }
        Ok(())
    }
}

/// Additional uncertainty fields on a constant.
#[derive(Clone, Debug)]
pub struct ConstantInfo {
    /// Standard uncertainty.
    pub standard: Option<Numbers>,
    /// Historic uncertainty value.
    pub legacy: Option<Numbers>,
    /// Distribution metadata and correlations.
    pub parameters: Parameters,
}

/// A typed D-SI measurement, including scalar and compact representations.
#[derive(Clone, Debug)]
pub struct Measurement {
    name: String,
    /// Primary numeric columns.
    pub values: Values,
    /// Explicit source metadata. Use Series::row for inherited values.
    pub metadata: Metadata,
    /// Local univariate or bivariate uncertainty.
    pub uncertainty: Option<Uncertainty>,
    /// Joint uncertainty for XML lists.
    pub joint: Option<Uncertainty>,
    /// Additional fields specific to constants.
    pub constant: Option<ConstantInfo>,
}

/// Effective metadata for a single point, borrowed without duplicating shared columns.
#[derive(Debug)]
pub struct Point<'a> {
    /// First component.
    pub first: &'a Number,
    /// Optional second component.
    pub second: Option<&'a Number>,
    /// Effective unit.
    pub unit: &'a Unit,
    /// Effective phase unit.
    pub phase: Option<&'a Unit>,
    /// Effective significant digit declaration.
    pub digits: Option<&'a str>,
    /// Active quantity kind identifier.
    pub kind: Option<&'a str>,
    /// Active unit identifier.
    pub unit_pid: Option<&'a str>,
    /// Active phase unit identifier.
    pub phase_pid: Option<&'a str>,
    /// Row-specific or inherited uncertainty, retaining any compact columns.
    pub uncertainty: Option<&'a Uncertainty>,
    /// Joint uncertainty of the entire series, distinct from component uncertainty.
    pub joint: Option<&'a Uncertainty>,
}

impl Measurement {
    /// Source element name, including XMLList suffixes.
    pub fn name(&self) -> &str {
        &self.name
    }
    /// Resolve a standalone scalar or compact row by zero-based index.
    pub fn point(&self, index: usize) -> Option<Point<'_>> {
        self.resolve(index, None)
    }
    fn resolve<'a>(&'a self, index: usize, series: Option<&'a Series>) -> Option<Point<'a>> {
        let n = self.values.first().len();
        let m = &self.metadata;
        let shared = series.map(|s| &s.defaults);
        let select = |local: &'a Option<Strings>, inherited: Option<&'a Strings>| {
            local
                .as_ref()
                .or(inherited)?
                .at(index, n)
                .map(String::as_str)
        };
        let polar = matches!(self.values, Values::Polar(..));
        Some(Point {
            first: self.values.first().get(index)?,
            second: self.values.second().and_then(|v| v.get(index)),
            unit: m
                .unit
                .as_ref()
                .or_else(|| shared?.unit.as_ref())?
                .at(index, n)?,
            phase: if polar {
                m.phase
                    .as_ref()
                    .or_else(|| shared?.phase.as_ref())?
                    .at(index, n)
            } else {
                None
            },
            digits: select(
                &m.digits,
                shared
                    .and_then(|s| s.digits.as_ref())
                    .or_else(|| series?.legacy_digits.as_ref()),
            ),
            kind: select(&m.kind, shared.and_then(|s| s.kind.as_ref())),
            unit_pid: select(&m.unit_pid, shared.and_then(|s| s.unit_pid.as_ref())),
            phase_pid: if polar {
                select(&m.phase_pid, shared.and_then(|s| s.phase_pid.as_ref()))
            } else {
                None
            },
            uncertainty: self.uncertainty.as_ref().or_else(|| {
                let s = series?;
                s.shared
                    .as_ref()
                    .or(s.legacy.as_ref())
                    .filter(|u| !matches!(u.estimate, Estimate::Empty))
            }),
            joint: self.joint.as_ref().or_else(|| series?.joint.as_ref()),
        })
    }

    fn read(node: Node<'_, '_>, row: bool, budget: &mut usize) -> Result<Self> {
        let name = node.tag_name().name();
        let compact = name.ends_with("XMLList");
        let complex = matches!(name, "complex" | "complexListXMLList");
        let interval = matches!(name, "realInterval" | "realIntervalXMLList");
        let constant = name == "constant";
        let mut f = Fields::new(node)?;
        // Reject too many compact points before allocating numeric columns.
        if *budget == 0 {
            return Err(Error::Limit("readings"));
        }
        if compact {
            f.limit_points(*budget);
        }
        let mut m = Metadata::default();
        if !interval {
            if complex {
                if !compact && f.peek() == "uniqueIDXMLList" {
                    m.ids = Some(f.column(true)?);
                }
            } else {
                m.ids = f.optional("uniqueID")?;
            }
        }
        m.label = f.optional("label")?;
        if !interval {
            m.kind = f.pid("quantityType")?;
        }
        let values = if interval {
            let lower = if f.matches("valueLowerBoundIncluded") {
                "valueLowerBoundIncluded"
            } else {
                "valueLowerBoundExcluded"
            };
            let low = Bound {
                values: f.required(lower)?,
            };
            let upper = if f.matches("valueUpperBoundIncluded") {
                "valueUpperBoundIncluded"
            } else {
                "valueUpperBoundExcluded"
            };
            Values::Interval(
                low,
                Bound {
                    values: f.required(upper)?,
                },
            )
        } else if complex {
            if f.matches("valueReal") {
                Values::Cartesian(f.required("valueReal")?, f.required("valueImag")?)
            } else {
                Values::Polar(f.required("valueMagnitude")?, f.required("valuePhase")?)
            }
        } else if constant {
            Values::Constant(f.required("value")?)
        } else {
            Values::Real(f.required("value")?)
        };
        let count = values.first().len();
        *budget = budget.checked_sub(count).ok_or(Error::Limit("readings"))?;
        if values.second().is_some_and(|v| v.len() != count) {
            return Err(Error::Invalid("component length"));
        }
        if !complex
            && m.ids
                .as_ref()
                .is_some_and(|ids| ids.values().len() != count)
        {
            return Err(Error::Invalid("ID count"));
        }
        m.unit = f.optional("unit")?;
        if m.unit.is_none() && !row {
            return Err(Error::Invalid("unit"));
        }
        let polar = matches!(values, Values::Polar(..));
        if polar {
            m.phase = f.optional("unitPhase")?;
            if m.phase.is_none() && !row {
                return Err(Error::Invalid("unitPhase"));
            }
        }
        m.unit_pid = f.pid("unitPid")?;
        if polar {
            m.phase_pid = f.pid("unitPhPid")?;
        }
        if interval {
            m.kind = f.pid("quantityType")?;
        } else if !complex {
            m.digits = f.optional("significantDigit")?;
        }
        m.time = f.optional("dateTime")?;
        m.check(count)?;
        let mut result = Self {
            name: name.into(),
            metadata: m,
            values,
            uncertainty: None,
            joint: None,
            constant: None,
        };
        if constant {
            result.constant = Some(ConstantInfo {
                standard: f.optional("valueStandardMU")?,
                legacy: f.optional("uncertainty")?,
                parameters: Parameters::read(&mut f, 1, false, false, false)?,
            });
        } else if !interval {
            let allowed: &[&str] = match (complex, compact, row) {
                (true, true, _) => &["measurementUncertaintyBivariateXMLList"],
                (true, false, _) => &[
                    "measurementUncertaintyBivariate",
                    "ellipsoidalRegion",
                    "rectangularRegion",
                ],
                (false, true, _) => &[
                    "measurementUncertaintyUnivariateXMLList",
                    "expandedUncXMLList",
                    "coverageIntervalXMLList",
                ],
                (false, false, true) => &[
                    "measurementUncertaintyUnivariate",
                    "measurementUncertaintyUnivaraite",
                    "expandedUnc",
                    "coverageInterval",
                ],
                _ => &[
                    "measurementUncertaintyUnivariate",
                    "expandedUnc",
                    "coverageInterval",
                ],
            };
            result.uncertainty = Uncertainty::optional(&mut f, allowed, count)?;
            if compact {
                let allowed: &[&str] = if complex {
                    &["measurementUncertaintyMultivariateXMLList"]
                } else {
                    &[
                        "measurementUncertaintyMultivariateXMLList",
                        "ellipsoidalRegionXMLList",
                        "rectangularRegionXMLList",
                    ]
                };
                result.joint = Uncertainty::optional(&mut f, allowed, count)?;
            }
        }
        f.finish()?;
        Ok(result)
    }
}

impl WriteXml for Measurement {
    fn write(&self, out: &mut String) {
        element(out, &self.name, |out| {
            let m = &self.metadata;
            m.ids.write(out);
            m.label.write(out);
            if !matches!(self.values, Values::Interval(..)) {
                m.kind.write(out);
            }
            match &self.values {
                Values::Real(v) | Values::Constant(v) => v.write(out),
                Values::Cartesian(a, b) | Values::Polar(a, b) => {
                    a.write(out);
                    b.write(out);
                }
                Values::Interval(a, b) => {
                    a.values.write(out);
                    b.values.write(out);
                }
            }
            m.unit.write(out);
            m.phase.write(out);
            m.unit_pid.write(out);
            m.phase_pid.write(out);
            if matches!(self.values, Values::Interval(..)) {
                m.kind.write(out);
            }
            m.digits.write(out);
            m.time.write(out);
            if let Some(c) = &self.constant {
                c.standard.write(out);
                c.legacy.write(out);
                c.parameters.write(out);
            }
            self.uncertainty.write(out);
            self.joint.write(out);
        })
    }
}

/// A realList or complexList with shared defaults and per-row overrides.
#[derive(Clone, Debug)]
pub struct Series {
    name: String,
    /// List metadata and defaults.
    pub defaults: Metadata,
    /// Alternative legacy spelling of listSignificantDigit.
    pub legacy_digits: Option<Strings>,
    /// Shared uncertainty.
    pub shared: Option<Uncertainty>,
    /// Legacy shared uncertainty.
    pub legacy: Option<Uncertainty>,
    /// Individual measurements in source order.
    pub rows: Vec<Measurement>,
    /// Joint uncertainty for the entire series.
    pub joint: Option<Uncertainty>,
}
impl Series {
    /// Row data after applying local overrides to shared defaults.
    pub fn row(&self, index: usize) -> Option<Point<'_>> {
        self.rows.get(index)?.resolve(0, Some(self))
    }
    fn read(node: Node<'_, '_>, budget: &mut usize) -> Result<Self> {
        let name = node.tag_name().name();
        let complex = name == "complexList";
        let mut f = Fields::new(node)?;
        let mut defaults = Metadata {
            label: f.optional("label")?,
            time: f.optional("dateTime")?,
            kind: f.pid("listQuantityType")?,
            unit: f.optional("listUnit")?,
            ..Default::default()
        };
        if complex {
            defaults.phase = f.optional("listUnitPhase")?;
        }
        defaults.unit_pid = f.pid("listUnitPid")?;
        let mut legacy_digits = None;
        if complex {
            defaults.phase_pid = f.pid("listUnitPhPid")?;
        } else {
            defaults.digits = f.optional("listSignificantDigit")?;
            legacy_digits = f.optional("listsignificantDigit")?;
        }
        let shared = Uncertainty::optional(
            &mut f,
            if complex {
                &["listMeasurementUncertaintyBivariate"]
            } else {
                &["listMeasurementUncertaintyUnivariate"]
            },
            1,
        )?;
        let legacy = Uncertainty::optional(
            &mut f,
            if complex {
                &["listBivariateUnc"]
            } else {
                &["listUnivariateUnc"]
            },
            1,
        )?;
        let mut rows = Vec::new();
        let item = if complex { "complex" } else { "real" };
        while f.peek() == item {
            rows.push(Measurement::read(f.take()?, true, budget)?);
        }
        if rows.is_empty() {
            return Err(Error::Invalid("empty row list"));
        }
        let joint = Uncertainty::optional(
            &mut f,
            &[
                "measurementUncertaintyMultivariate",
                "ellipsoidalRegion",
                "rectangularRegion",
            ],
            rows.len(),
        )?;
        f.finish()?;
        let series = Self {
            name: name.into(),
            defaults,
            legacy_digits,
            shared,
            legacy,
            rows,
            joint,
        };
        for i in 0..series.rows.len() {
            if series.row(i).is_none() {
                return Err(Error::Invalid("missing local or shared unit"));
            }
        }
        Ok(series)
    }
}
impl WriteXml for Series {
    fn write(&self, out: &mut String) {
        element(out, &self.name, |out| {
            let m = &self.defaults;
            m.label.write(out);
            m.time.write(out);
            m.kind.write(out);
            m.unit.write(out);
            m.phase.write(out);
            m.unit_pid.write(out);
            m.phase_pid.write(out);
            m.digits.write(out);
            self.legacy_digits.write(out);
            self.shared.write(out);
            self.legacy.write(out);
            self.rows.write(out);
            self.joint.write(out);
        });
    }
}

/// One of the D-SI 2.3.0 quantity structures.
#[derive(Clone, Debug)]
pub enum Quantity {
    /// Scalar, constant, interval or compact XML list.
    Measurement(Box<Measurement>),
    /// Explicit real or complex rows.
    Series(Box<Series>),
    /// Recursive list of lists and tables.
    List {
        /// List label.
        label: Option<Strings>,
        /// Timestamp.
        time: Option<Strings>,
        /// Ordered nested members.
        children: Vec<Quantity>,
    },
    /// Alternative representations of a single quantity, all from the same D-SI choice.
    Hybrid(Vec<Quantity>),
}

impl Quantity {
    /// Parse a standalone namespace-qualified D-SI fragment with default limits.
    pub fn parse(xml: &str) -> Result<Self> {
        Self::parse_with_limits(xml, Limits::default())
    }
    /// Parse with configurable document and expanded point limits.
    pub fn parse_with_limits(xml: &str, limits: Limits) -> Result<Self> {
        let doc = crate::certificate::document(xml, limits)?;
        let mut remaining = limits.readings;
        Self::read(doc.root_element(), &mut remaining)
    }
    pub(crate) fn read(node: Node<'_, '_>, budget: &mut usize) -> Result<Self> {
        let name = node.tag_name().name();
        match name {
            "real"
            | "complex"
            | "realListXMLList"
            | "complexListXMLList"
            | "constant"
            | "realInterval"
            | "realIntervalXMLList" => Ok(Self::Measurement(Box::new(Measurement::read(
                node, false, budget,
            )?))),
            "realList" | "complexList" => Ok(Self::Series(Box::new(Series::read(node, budget)?))),
            "list" | "hybrid" => {
                let mut f = Fields::new(node)?;
                let hybrid = name == "hybrid";
                let label = if hybrid { None } else { f.optional("label")? };
                let time = if hybrid {
                    None
                } else {
                    f.optional("dateTime")?
                };
                let first = f.peek().to_owned();
                let mut children = Vec::new();
                while !f.peek().is_empty() {
                    if (hybrid && (f.peek() != first || first == "hybrid"))
                        || (!hybrid
                            && !matches!(
                                f.peek(),
                                "list"
                                    | "realList"
                                    | "realListXMLList"
                                    | "complexList"
                                    | "complexListXMLList"
                            ))
                    {
                        return Err(Error::Invalid("D-SI list or hybrid member"));
                    }
                    children.push(Self::read(f.take()?, budget)?);
                }
                if children.is_empty() {
                    return Err(Error::Invalid("empty D-SI group"));
                }
                if hybrid {
                    Ok(Self::Hybrid(children))
                } else {
                    Ok(Self::List {
                        label,
                        time,
                        children,
                    })
                }
            }
            _ => Err(Error::Unsupported("D-SI quantity")),
        }
    }
    /// D-SI element name for this representation.
    pub fn name(&self) -> &str {
        match self {
            Self::Measurement(m) => &m.name,
            Self::Series(s) => &s.name,
            Self::List { .. } => "list",
            Self::Hybrid(_) => "hybrid",
        }
    }
    /// Regenerate the entire fragment from typed data.
    pub fn to_xml(&self) -> String {
        let mut out = String::new();
        self.write(&mut out);
        out
    }
}
impl WriteXml for Quantity {
    fn write(&self, out: &mut String) {
        match self {
            Self::Measurement(m) => m.write(out),
            Self::Series(s) => s.write(out),
            Self::List {
                label,
                time,
                children,
            } => element(out, "list", |out| {
                label.write(out);
                time.write(out);
                children.write(out)
            }),
            Self::Hybrid(items) => element(out, "hybrid", |out| items.write(out)),
        }
    }
}
