//! JCGM 106. Distinguish the distribution of the property from the observed
//! measurement used to decide acceptance.
mod normal;
use super::Bounds;
use crate::{
    dsi::{scalar_number, scalar_reading, Estimate, Quantity},
    gum::{decimal, grid, lift},
    monte_carlo::{divide, scaled, Limits},
    Decimal, Error, Result,
};
use num_bigint::BigInt;
use num_traits::{Signed, Zero};

/// Specific risks for one observed measurement. Exactly one risk applies.
#[derive(Debug)]
pub struct SpecificRisk {
    /// Whether the measurement lies in the acceptance interval.
    pub accepted: bool,
    /// Probability that the property lies in tolerance.
    pub conformity: Decimal,
    /// Probability of nonconformity.
    pub outside: Decimal,
    /// False acceptance risk for an accepted item.
    pub consumer: Option<Decimal>,
    /// False rejection risk for a rejected item.
    pub producer: Option<Decimal>,
}
/// Bounds justified by a coverage interval with no assumed density.
#[derive(Debug)]
pub struct ProbabilityBounds {
    /// Decision on the measurement.
    pub accepted: bool,
    /// Lower bound on conformity probability.
    pub minimum: Decimal,
    /// Upper bound on conformity probability.
    pub maximum: Decimal,
}
/// Unconditional probabilities over the process and measurement error.
#[derive(Debug)]
pub struct GlobalRisk {
    /// Conforming property.
    pub conformity: Decimal,
    /// Accepted measurement.
    pub acceptance: Decimal,
    /// Joint probability of nonconformity and acceptance.
    pub consumer: Decimal,
    /// Joint probability of conformity and rejection.
    pub producer: Decimal,
}
/// Inclusive tolerance and acceptance intervals in a common coordinate unit.
#[derive(Debug, Clone)]
pub struct ConformityRule {
    tolerance: Bounds,
    acceptance: Bounds,
}

fn probability(n: &BigInt, d: &BigInt, places: usize) -> Result<Decimal> {
    if d <= &BigInt::zero() {
        return Err(Error::Invalid("probability denominator"));
    }
    let scale = BigInt::from(10).pow(places as u32);
    let p = divide(n * &scale, d);
    if p.is_negative() || p > scale {
        return Err(Error::Invalid("probability range"));
    }
    decimal(&p, places)
}
fn report(accepted: bool, conformity: Decimal) -> Result<SpecificRisk> {
    let one = Decimal::from_int(1)?;
    let outside = one.checked_sub(&conformity)?;
    Ok(SpecificRisk {
        accepted,
        consumer: accepted.then(|| outside.clone()),
        producer: (!accepted).then(|| conformity.clone()),
        conformity,
        outside,
    })
}

// Samples from nonlinear models may have more places than the limits.
fn contains(b: &Bounds, x: &Decimal) -> Result<bool> {
    let s = (-x.exponent() as usize).max(28);
    let v = scaled(x, s)?;
    if s == 28 {
        return Ok(b.contains(&v));
    }
    Ok(b.scaled(&BigInt::from(10).pow((s - 28) as u32))
        .contains(&v))
}
fn check(n: usize, width: usize, limits: Limits) -> Result<()> {
    if n == 0 {
        return Err(Error::Invalid("empty sample"));
    }
    if n > limits.trials || n > limits.values / width {
        return Err(Error::Limit("conformity sample count"));
    }
    Ok(())
}
impl ConformityRule {
    /// Use the tolerance interval itself for acceptance unless another is supplied.
    pub fn new(tolerance: Bounds, acceptance: Option<Bounds>) -> Result<Self> {
        let acceptance = acceptance.unwrap_or_else(|| tolerance.clone());
        if tolerance.lower.is_some() != acceptance.lower.is_some()
            || tolerance.upper.is_some() != acceptance.upper.is_some()
        {
            return Err(Error::Invalid("acceptance endpoints"));
        }
        Ok(Self {
            tolerance,
            acceptance,
        })
    }
    /// Narrow acceptance by a positive width or widen it by a negative width.
    pub fn guarded(tolerance: Bounds, width: &Decimal) -> Result<Self> {
        let acceptance = tolerance.guarded(&lift(width)?)?;
        Ok(Self {
            tolerance,
            acceptance,
        })
    }
    /// Two-sided tolerance width divided by four standard uncertainties.
    pub fn capability(&self, u: &Decimal) -> Result<Decimal> {
        let (Some(lo), Some(hi)) = (&self.tolerance.lower, &self.tolerance.upper) else {
            return Err(Error::Invalid("two-sided tolerance required"));
        };
        if !u.is_positive() {
            return Err(Error::Invalid("positive standard uncertainty required"));
        }
        let index = divide((hi - lo) * grid(), &(lift(u)? * 4u8));
        if index.is_zero() && lo != hi {
            return Err(Error::Limit("capability precision"));
        }
        decimal(&index, 28)
    }
    /// Normal posterior with optional mean distinct from the measurement.
    pub fn normal(
        &self,
        measured: &Decimal,
        u: &Decimal,
        estimate: Option<&Decimal>,
    ) -> Result<SpecificRisk> {
        self.expanded_normal(
            measured,
            estimate.unwrap_or(measured),
            u,
            &Decimal::from_int(1)?,
        )
    }
    /// Normal posterior supplied as expanded uncertainty U and k. Standardize
    /// after multiplying distances by k to avoid rounding the ratio U/k.
    pub fn expanded_normal(
        &self,
        measured: &Decimal,
        mean: &Decimal,
        expanded: &Decimal,
        k: &Decimal,
    ) -> Result<SpecificRisk> {
        let factor = lift(k)?;
        if factor < grid() || expanded.is_negative() {
            return Err(Error::Invalid("normal uncertainty or factor"));
        }
        let mass = normal::mass(
            &self.tolerance.scaled(&factor),
            &(lift(mean)? * factor),
            &(lift(expanded)? * grid()),
        );
        report(
            contains(&self.acceptance, measured)?,
            probability(&mass, normal::scale(), 28)?,
        )
    }
    /// Normal error model for a symmetric maximum permissible error. Guarding
    /// includes the entire expanded uncertainty on each side.
    pub fn mpe_normal(
        error: &Decimal,
        limit: &Decimal,
        expanded: &Decimal,
        k: &Decimal,
        guarded: bool,
    ) -> Result<SpecificRisk> {
        let high = lift(limit)?;
        if high.is_negative() {
            return Err(Error::Invalid("negative MPE"));
        }
        let b = Bounds::checked(Some(-&high), Some(high.clone()))?;
        let mut r = Self::new(b, None)?.expanded_normal(error, error, expanded, k)?;
        if guarded && lift(error)?.abs() + lift(expanded)? > high {
            r = report(false, r.conformity)?
        }
        Ok(r)
    }
    /// Uniform posterior, including a point mass for equal endpoints.
    pub fn uniform(
        &self,
        measured: &Decimal,
        minimum: &Decimal,
        maximum: &Decimal,
    ) -> Result<SpecificRisk> {
        let (a, b) = (lift(minimum)?, lift(maximum)?);
        if a > b {
            return Err(Error::Invalid("reversed uniform support"));
        }
        let t = &self.tolerance;
        let p = if a == b {
            Decimal::from_int(i32::from(t.contains(&a)))?
        } else {
            let lo = t.lower.as_ref().map_or(&a, |x| x.max(&a));
            let hi = t.upper.as_ref().map_or(&b, |x| x.min(&b));
            probability(&(hi - lo).max(BigInt::zero()), &(b - a), 28)?
        };
        report(contains(&self.acceptance, measured)?, p)
    }
    /// Equally weighted posterior draws.
    pub fn samples(
        &self,
        measured: &Decimal,
        values: &[Decimal],
        limits: Limits,
    ) -> Result<SpecificRisk> {
        check(values.len(), 1, limits)?;
        let mut count = 0usize;
        for v in values {
            count += usize::from(contains(&self.tolerance, v)?)
        }
        report(
            contains(&self.acceptance, measured)?,
            probability(&count.into(), &values.len().into(), 28)?,
        )
    }
    /// Section 7.5 without assuming a posterior shape.
    pub fn interval(
        &self,
        measured: &Decimal,
        lo: &Decimal,
        hi: &Decimal,
        p: &Decimal,
    ) -> Result<ProbabilityBounds> {
        let one = Decimal::from_int(1)?;
        if lo.compare_quantity(hi).is_gt() || !p.is_positive() || p.compare_quantity(&one).is_gt() {
            return Err(Error::Invalid("coverage interval"));
        }
        let t = &self.tolerance;
        let inside = contains(t, lo)? && contains(t, hi)?;
        let outside = if let Some(l) = &t.lower {
            hi.compare_quantity(&decimal(l, 28)?).is_lt()
        } else {
            false
        } || if let Some(h) = &t.upper {
            lo.compare_quantity(&decimal(h, 28)?).is_gt()
        } else {
            false
        };
        Ok(ProbabilityBounds {
            accepted: contains(&self.acceptance, measured)?,
            minimum: if inside {
                p.clone()
            } else {
                Decimal::from_int(0)?
            },
            maximum: if outside { one.checked_sub(p)? } else { one },
        })
    }
    /// Assess a normal standardMU or expandedMU in the declared limit unit.
    pub fn normal_reading(&self, q: &Quantity, unit: &str) -> Result<SpecificRisk> {
        let (y, u, mu) = scalar_reading(q)?;
        if u != unit
            || mu
                .parameters
                .distribution
                .as_ref()
                .is_none_or(|d| d.values() != ["normal"])
        {
            return Err(Error::Invalid("unit or normal distribution"));
        }
        match &mu.estimate {
            Estimate::Standard(s) if mu.kind() == "standardMU" => {
                self.normal(y, scalar_number(s)?, None)
            }
            Estimate::Expanded(s, k, _) if mu.kind() == "expandedMU" => {
                self.expanded_normal(y, y, scalar_number(s)?, scalar_number(k)?)
            }
            _ => Err(Error::Invalid("normal uncertainty")),
        }
    }
    /// Read a D-SI coverage interval in the declared limit unit.
    pub fn interval_reading(&self, q: &Quantity, unit: &str) -> Result<ProbabilityBounds> {
        let (y, u, mu) = scalar_reading(q)?;
        let Estimate::Interval(s, l, h, p) = &mu.estimate else {
            return Err(Error::Invalid("coverage interval required"));
        };
        if u != unit || mu.kind() != "coverageIntervalMU" || scalar_number(s)?.is_negative() {
            return Err(Error::Invalid("interval metadata"));
        }
        self.interval(y, scalar_number(l)?, scalar_number(h)?, scalar_number(p)?)
    }
    /// Paired property and indication draws. Each row contributes to exactly one outcome.
    pub fn global_samples(&self, pairs: &[[Decimal; 2]], limits: Limits) -> Result<GlobalRisk> {
        check(pairs.len(), 2, limits)?;
        let mut counts = [0usize; 4];
        for [x, y] in pairs {
            let c = contains(&self.tolerance, x)?;
            let a = contains(&self.acceptance, y)?;
            for (counter, event) in counts.iter_mut().zip([c, a, !c && a, c && !a]) {
                *counter += usize::from(event)
            }
        }
        let p = |i: usize| probability(&counts[i].into(), &pairs.len().into(), 28);
        Ok(GlobalRisk {
            conformity: p(0)?,
            acceptance: p(1)?,
            consumer: p(2)?,
            producer: p(3)?,
        })
    }
    /// Annex A.5 normal process with independent additive normal error.
    /// Bias is the expected indication minus the true property.
    pub fn global_normal(
        &self,
        mean: &Decimal,
        process: &Decimal,
        measurement: &Decimal,
        bias: &Decimal,
    ) -> Result<GlobalRisk> {
        if process.is_negative() || measurement.is_negative() {
            return Err(Error::Invalid(
                "negative process or measurement uncertainty",
            ));
        }
        let (mu, s, m, b) = (lift(mean)?, lift(process)?, lift(measurement)?, lift(bias)?);
        let pc = normal::mass(&self.tolerance, &mu, &s);
        let (consumer, producer) =
            normal::risks(&self.tolerance, &self.acceptance, &mu, &s, &m, &b);
        let p = |x: &BigInt| probability(x, normal::scale(), 18);
        Ok(GlobalRisk {
            conformity: p(&pc)?,
            acceptance: p(&(&pc + &consumer - &producer))?,
            consumer: p(&consumer)?,
            producer: p(&producer)?,
        })
    }
}
