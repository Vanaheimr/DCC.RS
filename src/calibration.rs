//! Piecewise linear correction in indication order and maximum permissible errors.
//! The table uses the first reference's prefix. Output values use the live prefix.
use crate::{
    gum::{decimal, grid, lift, DccGum},
    monte_carlo::{divide, root, scaled, Limits},
    Decimal, Distribution, Error, Measurement, Result, Uncertainty,
};
use num_bigint::BigInt;
use num_traits::{Signed, Zero};
use std::sync::LazyLock;

// Reserve guard digits for the full SI prefix range and division at knots.
const PLACES: usize = 96;
static S: LazyLock<BigInt> = LazyLock::new(|| BigInt::from(10).pow(PLACES as u32));
fn fixed(x: &Decimal) -> Result<BigInt> {
    scaled(x, PLACES)
}
fn number(x: &BigInt) -> Result<Decimal> {
    decimal(x, PLACES)
}
fn compatible(x: &Measurement, other: &Measurement) -> Result<Measurement> {
    if !x.unit().same_unit_quantity(other.unit()) || (x.is_affine() && x.prefix() != other.prefix())
    {
        return Err(Error::Invalid("calibration unit"));
    }
    Ok(x.to_prefix(other.prefix())?)
}
fn standard(x: &Measurement) -> Result<BigInt> {
    let Some(u) = x.uncertainty() else {
        return Ok(BigInt::zero());
    };
    let k = fixed(&u.effective_coverage_factor())?;
    if !k.is_positive() {
        return Err(Error::Invalid("coverage factor"));
    }
    Ok(divide(fixed(u.magnitude())? * &*S, &k))
}
fn quadrature(a: &BigInt, b: &BigInt) -> BigInt {
    root(a * a + b * b, &BigInt::from(1))
}

#[derive(Debug)]
struct Point {
    x: BigInt,
    y: BigInt,
    u: BigInt,
    k: BigInt,
    expanded: BigInt,
}
fn point(reference: &Measurement, indicated: &Measurement, default_k: &Decimal) -> Result<Point> {
    if !default_k.is_positive() {
        return Err(Error::Invalid("coverage factor"));
    }
    let a = standard(reference)?;
    let b = standard(indicated)?;
    let u = quadrature(&a, &b);
    let single = match (a.is_zero(), b.is_zero()) {
        (false, true) => reference.uncertainty(),
        (true, false) => indicated.uncertainty(),
        _ => None,
    };
    let (k, expanded) = if let Some(source) = single.filter(|x| x.coverage_factor().is_some()) {
        (
            fixed(&source.effective_coverage_factor())?,
            fixed(source.magnitude())?,
        )
    } else {
        let k = fixed(default_k)?;
        let expanded = divide(&u * &k, &S);
        (k, expanded)
    };
    Ok(Point {
        x: fixed(indicated.value())?,
        y: fixed(reference.value())?,
        u,
        k,
        expanded,
    })
}

/// Sorted calibration points, paired before sorting.
#[derive(Debug)]
pub struct CalibrationCurve {
    coordinate: Measurement,
    points: Vec<Point>,
}
/// Correction and uncertainty in the prefix of the live observation.
#[derive(Debug)]
pub struct Evaluation {
    /// Corrected reading including combined uncertainty.
    pub corrected: Measurement,
    /// Correction added to the observed value.
    pub correction: Decimal,
    /// Estimated systematic error, opposite to the correction.
    pub systematic: Decimal,
    /// Expanded uncertainty from the calibration table alone.
    pub calibration: Decimal,
    /// Combined expanded uncertainty including the live observation.
    pub combined: Decimal,
    /// Expansion factor used for the result.
    pub k: Decimal,
    /// True only outside the inclusive calibration range.
    pub extrapolated: bool,
    /// Left point of the selected segment, zero based.
    pub segment: usize,
}
/// Allowed absolute error is the larger of the floor and the percentage of the absolute reference.
#[derive(Debug)]
pub struct Mpe {
    /// Relative limit in percent, strictly positive.
    pub percent: Decimal,
    /// Absolute minimum in the reference prefix, or live prefix for a curve.
    pub floor: Decimal,
    /// Subtract the expanded uncertainty before comparing the error.
    pub guarded: bool,
}
/// Evidence for an inclusive MPE decision.
#[derive(Debug)]
pub struct MpeResult {
    /// Whether absolute error fits within the guarded limit.
    pub compliant: bool,
    /// Indication minus reference.
    pub systematic: Decimal,
    /// Limit before applying the guard.
    pub limit: Decimal,
    /// Signed limit remaining after the guard.
    pub guard: Decimal,
    /// Expanded uncertainty used in the decision.
    pub uncertainty: Decimal,
}
impl Mpe {
    fn assess(&self, reference: &Decimal, error: &Decimal, u: &Decimal) -> Result<MpeResult> {
        if !self.percent.is_positive() || self.floor.is_negative() || u.is_negative() {
            return Err(Error::Invalid("MPE parameters"));
        }
        let relative = crate::monte_carlo::multiply(reference, &self.percent)?.rescale(-2)?;
        let zero = Decimal::from_int(0)?;
        let magnitude = |x: &Decimal| -> Result<Decimal> {
            Ok(if x.is_negative() {
                zero.checked_sub(x)?
            } else {
                x.clone()
            })
        };
        let mut limit = magnitude(&relative)?;
        if limit.compare_quantity(&self.floor).is_lt() {
            limit = self.floor.clone()
        }
        let guard = if self.guarded {
            limit.checked_sub(u)?
        } else {
            limit.clone()
        };
        Ok(MpeResult {
            compliant: !magnitude(error)?.compare_quantity(&guard).is_gt(),
            systematic: error.clone(),
            limit,
            guard,
            uncertainty: u.clone(),
        })
    }
    /// Compare simultaneous readings in the reference prefix.
    pub fn check(
        &self,
        live: &Measurement,
        reference: &Measurement,
        k: &Decimal,
    ) -> Result<MpeResult> {
        let p = point(reference, &compatible(live, reference)?, k)?;
        self.assess(
            reference.value(),
            &number(&(p.x - p.y))?,
            &number(&p.expanded)?,
        )
    }
    /// Assess an evaluated curve, retaining the chosen uncertainty model.
    pub fn check_evaluation(&self, e: &Evaluation) -> Result<MpeResult> {
        self.assess(e.corrected.value(), &e.systematic, &e.combined)
    }
}
impl CalibrationCurve {
    /// Pair observations by position and reject repeated normalized indications.
    pub fn new(reference: &[Measurement], indicated: &[Measurement]) -> Result<Self> {
        if reference.len() != indicated.len() || reference.len() < 2 {
            return Err(Error::Invalid("calibration points"));
        }
        if reference.len() > Limits::default().trials {
            return Err(Error::Limit("calibration points"));
        }
        let origin = &reference[0];
        let k = Decimal::from_int(2)?;
        let mut points = reference
            .iter()
            .zip(indicated)
            .map(|(r, i)| point(&compatible(r, origin)?, &compatible(i, origin)?, &k))
            .collect::<Result<Vec<_>>>()?;
        points.sort_by(|a, b| a.x.cmp(&b.x));
        if points.windows(2).any(|p| p[0].x == p[1].x) {
            return Err(Error::Invalid("calibration points"));
        }
        Ok(Self {
            coordinate: origin.clone(),
            points,
        })
    }
    /// Use two D-SI real lists in structured or compact form.
    pub fn from_dsi(
        reference: &crate::dsi::Quantity,
        indicated: &crate::dsi::Quantity,
    ) -> Result<Self> {
        Self::new(&reference.measurements()?, &indicated.measurements()?)
    }
    /// Interpolate standard uncertainties and combine the live reading in quadrature.
    pub fn evaluate(&self, live: &Measurement, extrapolate: bool) -> Result<Evaluation> {
        self.evaluate_inner(live, extrapolate, None)
    }
    /// Propagate correlated corrections (sorted by indication) followed by the
    /// live observation. At an interior knot use the slope on its right.
    pub fn evaluate_correlated(
        &self,
        live: &Measurement,
        correlations: &[Vec<Decimal>],
        k: &Decimal,
        extrapolate: bool,
    ) -> Result<Evaluation> {
        if !k.is_positive() {
            return Err(Error::Invalid("coverage factor"));
        }
        let n = self.points.len() + 1;
        if n > crate::gum::MAX_DIMENSION {
            return Err(Error::Limit("correlation dimension"));
        }
        // Validate the entire matrix even when only three coefficients are active.
        DccGum::from_correlations(&vec![Decimal::from_int(1)?; n], correlations)?;
        self.evaluate_inner(live, extrapolate, Some((correlations, k)))
    }
    fn evaluate_inner(
        &self,
        live: &Measurement,
        extrapolate: bool,
        model: Option<(&[Vec<Decimal>], &Decimal)>,
    ) -> Result<Evaluation> {
        let normalized = compatible(live, &self.coordinate)?;
        let x = fixed(normalized.value())?;
        let n = self.points.len();
        let outside = x < self.points[0].x || x > self.points[n - 1].x;
        if outside && !extrapolate {
            return Err(Error::Invalid("calibration range"));
        }
        let segment = self
            .points
            .partition_point(|p| p.x <= x)
            .saturating_sub(1)
            .min(n - 2);
        let (a, b) = (&self.points[segment], &self.points[segment + 1]);
        let span = &b.x - &a.x;
        let offset = &x - &a.x;
        let left = &span - &offset;
        let blend = |a: &BigInt, b: &BigInt| divide(&left * a + &offset * b, &span);
        let correction = blend(&a.y, &b.y) - &x;
        let live_u = standard(&normalized)?;
        let (expanded, combined, k) = if let Some((r, factor)) = model {
            let k = fixed(factor)?;
            let indices = [segment, segment + 1, n];
            // Keep the interpolation denominator outside the quadratic form.
            let weighted = [&left * &a.u, &offset * &b.u, (&b.y - &a.y) * live_u];
            let mut variance = BigInt::zero();
            let mut cal = BigInt::zero();
            let denominator = span.pow(2) * grid() * S.pow(2);
            for (i, &row) in indices.iter().enumerate() {
                for j in 0..=i {
                    variance += &weighted[i]
                        * &weighted[j]
                        * lift(&r[row][indices[j]])?
                        * if i == j { 1u8 } else { 2 };
                }
                if i == 1 {
                    cal = root(&variance * k.pow(2), &denominator)
                }
            }
            (cal, root(variance * k.pow(2), &denominator), k)
        } else {
            let same = a.k == b.k;
            let k = if same { a.k.clone() } else { &*S * 2u8 };
            let u = blend(&a.u, &b.u).max(BigInt::zero());
            let expanded = if same {
                blend(&a.expanded, &b.expanded).max(BigInt::zero())
            } else {
                divide(&u * &k, &S)
            };
            let combined = if live_u.is_zero() {
                expanded.clone()
            } else {
                divide(quadrature(&u, &live_u) * &k, &S)
            };
            (expanded, combined, k)
        };
        let shift =
            i32::from(self.coordinate.prefix().exponent()) - i32::from(live.prefix().exponent());
        let convert = |v: &BigInt| -> Result<Decimal> { Ok(number(v)?.rescale(shift)?) };
        let k = number(&k)?;
        let combined = convert(&combined)?;
        let uncertainty = if model.is_some() || !combined.is_zero() || live.uncertainty().is_some()
        {
            let p = if model.is_none() && k.compare_quantity(&Decimal::from_int(2)?).is_eq() {
                Some(Decimal::parse("0.95")?)
            } else {
                None
            };
            Some(Uncertainty::new(
                combined.clone(),
                Some(k.clone()),
                p,
                model.is_none().then_some(Distribution::Normal),
                None,
            )?)
        } else {
            None
        };
        let delta = convert(&correction)?;
        let corrected = Measurement::new(
            live.value().checked_add(&delta)?,
            live.unit().clone(),
            live.prefix(),
            uncertainty,
        )?;
        Ok(Evaluation {
            corrected,
            correction: delta,
            systematic: convert(&-correction)?,
            calibration: convert(&expanded)?,
            combined,
            k,
            extrapolated: outside,
            segment,
        })
    }
}
