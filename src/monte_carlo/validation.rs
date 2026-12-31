//! JCGM 101 section 8. Comparing two intervals cannot establish convergence.
use super::*;
use crate::{
    dsi::{scalar_number, scalar_reading, Estimate, Quantity},
    gum::GumResult,
};

/// Endpoint comparison using the precision of the Monte Carlo standard uncertainty.
#[derive(Debug)]
pub struct Comparison {
    /// Lower endpoint of the symmetric GUM interval.
    pub gum_lower: Decimal,
    /// Upper endpoint of the symmetric GUM interval.
    pub gum_upper: Decimal,
    /// Absolute difference between lower endpoints.
    pub lower_difference: Decimal,
    /// Absolute difference between upper endpoints.
    pub upper_difference: Decimal,
    /// Numerical tolerance delta at the requested precision.
    pub delta: Decimal,
    /// Both differences are at most delta.
    pub agree: bool,
}
/// Outcome of an adaptive validation run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValidationStatus {
    /// Stable simulation and matching intervals.
    Validated,
    /// Stable simulation and at least one endpoint outside tolerance.
    NotValidated,
    /// Trial budget exhausted before convergence.
    Inconclusive,
}
/// Evidence supporting the validation outcome.
#[derive(Debug)]
pub struct Validation {
    /// Comparison at delta, even when convergence was inconclusive.
    pub comparison: Comparison,
    /// Pooled simulation with stopping tolerance delta / 5.
    pub simulation: AdaptiveResult<Scalar>,
    /// Conclusion for this model and probability.
    pub status: ValidationStatus,
}

fn difference(a: &Decimal, b: &Decimal) -> Result<Decimal> {
    Ok(if a.compare_quantity(b).is_lt() {
        b.checked_sub(a)?
    } else {
        a.checked_sub(b)?
    })
}

fn compare(
    estimate: &Decimal,
    expanded: &Decimal,
    lower: &Decimal,
    upper: &Decimal,
    u: &Decimal,
    digits: usize,
) -> Result<Comparison> {
    if !(1..=2).contains(&digits)
        || expanded.is_negative()
        || u.is_negative()
        || lower.compare_quantity(upper).is_gt()
    {
        return Err(Error::Invalid("GUM interval comparison"));
    }
    let gum_lower = estimate.checked_sub(expanded)?;
    let gum_upper = estimate.checked_add(expanded)?;
    let lower_difference = difference(&gum_lower, lower)?;
    let upper_difference = difference(&gum_upper, upper)?;
    let delta = tolerance(u, digits)?;
    let agree = !lower_difference.compare_quantity(&delta).is_gt()
        && !upper_difference.compare_quantity(&delta).is_gt();
    Ok(Comparison {
        gum_lower,
        gum_upper,
        lower_difference,
        upper_difference,
        delta,
        agree,
    })
}

/// Compare an expandedMU prediction and a coverageIntervalMU observation.
/// Both quantities must use identical coordinate units and an explicit common probability.
pub fn compare_intervals(gum: &Quantity, mc: &Quantity, digits: usize) -> Result<Comparison> {
    let (estimate, unit, g) = scalar_reading(gum)?;
    let (_, other, m) = scalar_reading(mc)?;
    let (Estimate::Expanded(expanded, k, p), Estimate::Interval(u, lo, hi, q)) =
        (&g.estimate, &m.estimate)
    else {
        return Err(Error::Invalid(
            "expected expanded and interval uncertainties",
        ));
    };
    let probability = scalar_number(p)?;
    if unit != other
        || g.kind() != "expandedMU"
        || m.kind() != "coverageIntervalMU"
        || scalar_number(k)?
            .compare_quantity(&Decimal::from_int(1)?)
            .is_lt()
        || !probability.compare_quantity(scalar_number(q)?).is_eq()
    {
        return Err(Error::Invalid("incompatible interval metadata"));
    }
    Coverage::new(probability.clone())?;
    compare(
        estimate,
        scalar_number(expanded)?,
        scalar_number(lo)?,
        scalar_number(hi)?,
        scalar_number(u)?,
        digits,
    )
}

impl GumResult {
    /// Validate this prediction using the supplied output estimate and measurement model.
    /// The caller specifies the probability associated with the expansion factor.
    pub fn validate_with_monte_carlo(
        &self,
        estimate: &Decimal,
        options: Adaptive,
        coverage: &Coverage,
        interval: Interval,
        model: impl FnMut() -> Result<Decimal>,
    ) -> Result<Validation> {
        if self.expanded_uncertainty.is_negative() || !self.coverage_factor.is_positive() {
            return Err(Error::Invalid("GUM prediction"));
        }
        let simulation = adaptive_scalar(options, coverage, interval, true, model)?;
        let mc = &simulation.result;
        let comparison = compare(
            estimate,
            &self.expanded_uncertainty,
            &mc.lower,
            &mc.upper,
            &mc.u,
            options.digits,
        )?;
        let status = if !simulation.converged {
            ValidationStatus::Inconclusive
        } else if comparison.agree {
            ValidationStatus::Validated
        } else {
            ValidationStatus::NotValidated
        };
        Ok(Validation {
            comparison,
            simulation,
            status,
        })
    }
}
