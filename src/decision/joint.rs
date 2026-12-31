use super::{identifiers, measurement, number, Bounds};
use crate::{
    dsi::Unit,
    gum::{grid, lift, validate, MAX_DIMENSION},
    model::{Quantity, StatementMetaData},
    Decimal, Error, Result,
};
use num_bigint::BigInt;
use num_traits::Signed;

#[derive(Clone, Debug)]
enum Region {
    Cartesian(Vec<Bounds>),
    Ellipsoid {
        center: Vec<BigInt>,
        shape: Vec<Vec<BigInt>>,
        radius: BigInt,
    },
}
/// Closed multivariate region in the supplied coordinate units.
#[derive(Clone, Debug)]
pub struct JointRegion(Region);
fn dimension(n: usize) -> Result<()> {
    if !(2..=MAX_DIMENSION).contains(&n) {
        return Err(Error::Invalid("joint decision dimension"));
    }
    Ok(())
}
fn values(xs: &[Decimal]) -> Result<Vec<BigInt>> {
    xs.iter().map(lift).collect()
}
impl JointRegion {
    /// Cartesian product of inclusive intervals.
    pub fn cartesian(axes: Vec<Bounds>) -> Result<Self> {
        dimension(axes.len())?;
        Ok(Self(Region::Cartesian(axes)))
    }
    /// Ellipsoid with positive radius and symmetric positive semidefinite shape.
    pub fn ellipsoid(center: &[Decimal], shape: &[Vec<Decimal>], radius: &Decimal) -> Result<Self> {
        let n = center.len();
        dimension(n)?;
        let radius = lift(radius)?;
        if !radius.is_positive() || shape.len() != n || shape.iter().any(|r| r.len() != n) {
            return Err(Error::Invalid("ellipsoid radius or shape"));
        }
        let shape = shape
            .iter()
            .map(|r| values(r))
            .collect::<Result<Vec<_>>>()?;
        validate(&shape)?;
        Ok(Self(Region::Ellipsoid {
            center: values(center)?,
            shape,
            radius,
        }))
    }
    fn len(&self) -> usize {
        match &self.0 {
            Region::Cartesian(b) => b.len(),
            Region::Ellipsoid { center, .. } => center.len(),
        }
    }
    fn text(&self) -> String {
        let row =
            |r: &[BigInt]| format!("[{}]", r.iter().map(number).collect::<Vec<_>>().join(","));
        match &self.0 {
            Region::Cartesian(b) => format!(
                "box({})",
                b.iter().map(Bounds::text).collect::<Vec<_>>().join(",")
            ),
            Region::Ellipsoid {
                center,
                shape,
                radius,
            } => format!(
                "ellipsoid({},[{}],{})",
                row(center),
                shape.iter().map(|r| row(r)).collect::<Vec<_>>().join(","),
                number(radius)
            ),
        }
    }
    /// Exact membership including the boundary and any singular support.
    pub fn contains(&self, point: &[Decimal]) -> Result<bool> {
        if self.len() != point.len() {
            return Err(Error::Invalid("joint point dimension"));
        }
        // Gaussian draws can have more fractional places than the rule.
        // Scale all point coordinates together, without rounding at an edge.
        let places = crate::monte_carlo::scale_of(point.iter())?.max(28);
        let factor = BigInt::from(10).pow((places - 28) as u32);
        let x = point
            .iter()
            .map(|v| crate::monte_carlo::scaled(v, places))
            .collect::<Result<Vec<_>>>()?;
        Ok(match &self.0 {
            Region::Cartesian(b) => b.iter().zip(x).all(|(a, v)| a.scaled(&factor).contains(&v)),
            Region::Ellipsoid {
                center,
                shape,
                radius,
            } => {
                // The augmented matrix [shape, delta; delta^T, radius^2] is PSD
                // exactly on the ellipsoid, even when the shape is singular.
                // Scale the first n rows and columns by S*factor and the last by S.
                let s = grid();
                let shape_scale = &s * &factor * &factor;
                let mut block = Vec::with_capacity(x.len() + 1);
                let mut last = Vec::with_capacity(x.len() + 1);
                for ((row, v), c) in shape.iter().zip(x).zip(center) {
                    let delta = (v - c * &factor) * &s;
                    let mut r: Vec<_> = row.iter().map(|y| y * &shape_scale).collect();
                    r.push(delta.clone());
                    block.push(r);
                    last.push(delta);
                }
                last.push(radius * radius);
                block.push(last);
                validate(&block).is_ok()
            }
        })
    }
}

/// Joint binary decision with separate tolerance and acceptance regions.
#[derive(Clone, Debug)]
pub struct JointRule {
    units: Vec<Unit>,
    tolerance: JointRegion,
    acceptance: Option<JointRegion>,
    convention: String,
}
impl JointRule {
    /// Omit the acceptance region for simple acceptance.
    pub fn new(
        units: &[&str],
        tolerance: JointRegion,
        acceptance: Option<JointRegion>,
    ) -> Result<Self> {
        let a = acceptance.as_ref().unwrap_or(&tolerance);
        if units.len() != tolerance.len() || units.len() != a.len() {
            return Err(Error::Invalid("joint decision units"));
        }
        let convention = format!(
            "DCC-Joint/1 T={} A={} units=[{}]",
            tolerance.text(),
            a.text(),
            units.join(",")
        );
        Ok(Self {
            units: units.iter().map(|u| u.parse()).collect::<Result<_>>()?,
            tolerance,
            acceptance,
            convention,
        })
    }
    /// Test the tolerance region.
    pub fn conforms(&self, point: &[Decimal]) -> Result<bool> {
        self.tolerance.contains(point)
    }
    /// Test the acceptance region.
    pub fn accepts(&self, point: &[Decimal]) -> Result<bool> {
        self.acceptance
            .as_ref()
            .unwrap_or(&self.tolerance)
            .contains(point)
    }
    /// Canonical convention for the DCC statement.
    pub fn convention(&self) -> &str {
        &self.convention
    }
    /// Link a single aggregate decision to all coordinates in input order.
    pub fn statement(&self, quantities: &[&Quantity]) -> Result<StatementMetaData> {
        if quantities.len() != self.units.len() {
            return Err(Error::Invalid("joint quantity count"));
        }
        let ids = identifiers(quantities)?;
        let mut x = Vec::new();
        for (q, u) in quantities.iter().zip(&self.units) {
            let m = measurement(q)?;
            let p = m.point(0).ok_or(Error::Invalid("joint reading"))?;
            if p.unit != u {
                return Err(Error::Invalid("joint reading unit"));
            }
            x.push(
                p.first
                    .decimal()
                    .ok_or(Error::Invalid("non-finite reading"))?
                    .clone(),
            );
        }
        Ok(StatementMetaData {
            ref_id: Some(ids),
            convention: Some(self.convention.clone()),
            conformity: Some(if self.accepts(&x)? { "pass" } else { "fail" }.into()),
            ..Default::default()
        })
    }
}
