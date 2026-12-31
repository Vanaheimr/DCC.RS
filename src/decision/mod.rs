//! Exact ILAC-G8 decisions for D-SI real quantities. Limits use the GUM
//! decimal grid. Expanded guards retain the full product precision.
//! Statement matching checks the declared decision, independently of trust.
mod conformity;
mod joint;
use crate::{
    dsi::{self, Estimate, Unit},
    gum::{grid, lift},
    model::{Quantity, StatementMetaData},
    Decimal, Error, Result,
};
pub use conformity::{ConformityRule, GlobalRisk, ProbabilityBounds, SpecificRisk};
pub use joint::{JointRegion, JointRule};
use num_bigint::BigInt;
use num_traits::Signed;
use std::collections::HashSet;

/// An inclusive tolerance or acceptance interval with at least one endpoint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bounds {
    lower: Option<BigInt>,
    upper: Option<BigInt>,
}
fn number(x: &BigInt) -> String {
    let digits = format!("{:029}", x.abs());
    let (a, b) = digits.split_at(digits.len() - 28);
    let b = b.trim_end_matches('0');
    let sign = if x.is_negative() { "-" } else { "" };
    if b.is_empty() {
        format!("{sign}{a}")
    } else {
        format!("{sign}{a}.{b}")
    }
}
impl Bounds {
    /// Omit either endpoint for a one-sided interval.
    pub fn new(lower: Option<&Decimal>, upper: Option<&Decimal>) -> Result<Self> {
        Self::checked(lower.map(lift).transpose()?, upper.map(lift).transpose()?)
    }
    fn checked(lower: Option<BigInt>, upper: Option<BigInt>) -> Result<Self> {
        if lower.is_none() && upper.is_none()
            || lower
                .as_ref()
                .zip(upper.as_ref())
                .is_some_and(|(l, h)| l > h)
        {
            return Err(Error::Invalid("decision bounds"));
        }
        Ok(Self { lower, upper })
    }
    fn text(&self) -> String {
        let edge = |x: &Option<BigInt>| x.as_ref().map(number).unwrap_or_else(|| "*".into());
        format!("[{},{}]", edge(&self.lower), edge(&self.upper))
    }
    fn scaled(&self, factor: &BigInt) -> Self {
        Self {
            lower: self.lower.as_ref().map(|x| x * factor),
            upper: self.upper.as_ref().map(|x| x * factor),
        }
    }
    fn guarded(&self, w: &BigInt) -> Result<Self> {
        Self::checked(
            self.lower.as_ref().map(|x| x + w),
            self.upper.as_ref().map(|x| x - w),
        )
    }
    fn contains(&self, x: &BigInt) -> bool {
        self.lower.as_ref().is_none_or(|l| l <= x) && self.upper.as_ref().is_none_or(|h| h >= x)
    }
}

/// Reporting convention.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Pass or fail.
    Binary,
    /// Four statuses with conditional edges.
    NonBinary,
    /// Pass or noPass.
    PassOnly,
    /// Fail or noFail.
    FailOnly,
}
/// Choose one guard policy per rule.
#[derive(Clone, Debug)]
pub enum Guard {
    /// Acceptance equals tolerance.
    Simple,
    /// Explicit, possibly asymmetric acceptance limits.
    Acceptance(Bounds),
    /// Signed width applied to each finite edge.
    Fixed(Decimal),
    /// Signed multiplier of the reading's expanded uncertainty.
    Expanded(Decimal),
}
/// A status in the DCC conformity vocabulary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Accepted.
    Pass,
    /// Rejected.
    Fail,
    /// Within tolerance on the guarded side of an inner edge.
    ConditionalPass,
    /// Outside tolerance up to and including the outer edge.
    ConditionalFail,
    /// Pass was not established.
    NoPass,
    /// Fail was not established.
    NoFail,
}
impl Status {
    /// DCC XML spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Fail => "fail",
            Self::ConditionalPass => "conditionalPass",
            Self::ConditionalFail => "conditionalFail",
            Self::NoPass => "noPass",
            Self::NoFail => "noFail",
        }
    }
}
/// A scalar rule with validated bounds and an exact unit spelling.
#[derive(Debug, Clone)]
pub struct DecisionRule {
    mode: Mode,
    unit: Unit,
    tolerance: Bounds,
    acceptance: Bounds,
    multiplier: Option<BigInt>,
    convention: String,
}
impl DecisionRule {
    /// Validate fixed acceptance limits or a reading-dependent guard.
    pub fn new(mode: Mode, unit: &str, tolerance: Bounds, guard: Guard) -> Result<Self> {
        let (a, r) = match guard {
            Guard::Simple => (tolerance.clone(), None),
            Guard::Acceptance(bounds) => (bounds, None),
            Guard::Fixed(w) => (tolerance.guarded(&lift(&w)?)?, None),
            Guard::Expanded(r) => (tolerance.clone(), Some(lift(&r)?)),
        };
        let t = &tolerance;
        if t.lower.is_some() != a.lower.is_some() || t.upper.is_some() != a.upper.is_some() {
            return Err(Error::Invalid("acceptance endpoints"));
        }
        if mode == Mode::NonBinary
            && (a.lower < t.lower
                || a.upper > t.upper
                || r.as_ref().is_some_and(Signed::is_negative))
        {
            return Err(Error::Invalid("negative non-binary guard"));
        }
        let name = match mode {
            Mode::Binary => "binary",
            Mode::NonBinary => "nonBinary",
            Mode::PassOnly => "passOnly",
            Mode::FailOnly => "failOnly",
        };
        let policy = match &r {
            Some(v) => format!("w={}*U", number(v)),
            None => format!("AL={}", a.text()),
        };
        let convention = format!("DCC-Decision/1 {name} TL={} {policy} unit={unit}", t.text());
        Ok(Self {
            mode,
            unit: unit.parse()?,
            tolerance,
            acceptance: a,
            multiplier: r,
            convention,
        })
    }
    /// Canonical convention for the DCC statement.
    pub fn convention(&self) -> &str {
        &self.convention
    }
    /// Classify a reading in the given unit, optionally using expanded uncertainty.
    pub fn decide(
        &self,
        value: &Decimal,
        unit: &str,
        expanded: Option<&Decimal>,
    ) -> Result<Status> {
        if unit != self.unit.as_str() {
            return Err(Error::Invalid("decision unit"));
        }
        let x = lift(value)?;
        if let Some(r) = &self.multiplier {
            let u = lift(expanded.ok_or(Error::Invalid("missing expanded uncertainty"))?)?;
            if u.is_negative() {
                return Err(Error::Invalid("negative expanded uncertainty"));
            }
            let t = self.tolerance.scaled(&grid());
            let a = t.guarded(&(u * r))?;
            Ok(self.classify(&(x * grid()), &t, &a))
        } else {
            Ok(self.classify(&x, &self.tolerance, &self.acceptance))
        }
    }
    fn classify(&self, x: &BigInt, t: &Bounds, a: &Bounds) -> Status {
        use Status::*;
        if self.mode != Mode::NonBinary {
            return match (a.contains(x), self.mode) {
                (true, Mode::FailOnly) => NoFail,
                (false, Mode::PassOnly) => NoPass,
                (true, _) => Pass,
                (false, _) => Fail,
            };
        }
        if let (Some(tl), Some(al)) = (&t.lower, &a.lower) {
            if x < tl {
                return if tl - x <= al - tl {
                    ConditionalFail
                } else {
                    Fail
                };
            }
            if al > tl && x <= al {
                return ConditionalPass;
            }
        }
        if let (Some(th), Some(ah)) = (&t.upper, &a.upper) {
            if x > th {
                return if x - th <= th - ah {
                    ConditionalFail
                } else {
                    Fail
                };
            }
            if ah < th && x >= ah {
                return ConditionalPass;
            }
        }
        Pass
    }
    /// Compute one status per identified quantity in document order.
    pub fn statement(&self, quantities: &[&Quantity]) -> Result<StatementMetaData> {
        let ids = identifiers(quantities)?;
        let mut statuses = Vec::new();
        for q in quantities {
            let m = measurement(q)?;
            let p = m.point(0).ok_or(Error::Invalid("scalar reading"))?;
            let expanded =
                p.uncertainty
                    .filter(|u| u.kind() == "expandedMU")
                    .and_then(|u| match &u.estimate {
                        Estimate::Expanded(v, _, _) => v.at(0, 1)?.decimal(),
                        _ => None,
                    });
            statuses.push(
                self.decide(
                    p.first
                        .decimal()
                        .ok_or(Error::Invalid("non-finite reading"))?,
                    p.unit.as_str(),
                    expanded,
                )?
                .as_str(),
            );
        }
        Ok(StatementMetaData {
            ref_id: Some(ids),
            convention: Some(self.convention.clone()),
            conformity: (statuses.len() == 1).then(|| statuses[0].into()),
            conformity_xml_list: (statuses.len() > 1).then(|| statuses.join(" ")),
            ..Default::default()
        })
    }
}
fn measurement(q: &Quantity) -> Result<Box<dsi::Measurement>> {
    if let Some(real) = &q.real {
        if let dsi::Quantity::Measurement(m) = real.quantity()? {
            if m.name() == "real" {
                return Ok(m);
            }
        }
    }
    Err(Error::Invalid("expected a D-SI real"))
}
fn identifiers(quantities: &[&Quantity]) -> Result<String> {
    if quantities.is_empty() {
        return Err(Error::Invalid("empty decision"));
    }
    let mut ids = Vec::new();
    let mut seen = HashSet::new();
    for q in quantities {
        let id =
            q.id.as_deref()
                .ok_or(Error::Invalid("missing quantity id"))?;
        if id.is_empty() || id.contains(char::is_whitespace) || !seen.insert(id) {
            return Err(Error::Invalid("quantity id"));
        }
        ids.push(id);
    }
    Ok(ids.join(" "))
}
/// Compare an independently recomputed decision with an issued statement.
/// XML list whitespace is insignificant. Order and scalar/list shape matter.
pub fn matches_statement(expected: &StatementMetaData, actual: &StatementMetaData) -> bool {
    fn same(a: &Option<String>, b: &Option<String>) -> bool {
        match (a, b) {
            (Some(a), Some(b)) => a.split_ascii_whitespace().eq(b.split_ascii_whitespace()),
            (None, None) => true,
            _ => false,
        }
    }
    expected.convention == actual.convention
        && same(&expected.ref_id, &actual.ref_id)
        && expected.conformity == actual.conformity
        && same(&expected.conformity_xml_list, &actual.conformity_xml_list)
}
