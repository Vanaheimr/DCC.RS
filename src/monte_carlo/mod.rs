//! Deterministic Monte Carlo propagation for scalar and vector measurement models.
//! Keep coordinate units consistent across trials. Use the same stream for all
//! inputs of a trial. SplitMix64 is for reproducible simulation only.
mod joint;
mod sampler;
mod validation;
use crate::{
    gum::{decimal, MAX_DIMENSION},
    Decimal, Error, Result,
};
pub use joint::*;
use num_bigint::BigInt;
use num_traits::{One, Signed, ToPrimitive, Zero};
pub use sampler::{multiply, Gaussian, Sampler};
pub use validation::{compare_intervals, Comparison, Validation, ValidationStatus};

/// Bounds checked before drawing the requested trial budget.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Maximum trials, including all adaptive batches.
    pub trials: usize,
    /// Maximum scalar values across the output rows.
    pub values: usize,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            trials: 1_000_000,
            values: 2_000_000,
        }
    }
}
impl Limits {
    fn check(self, n: usize, width: usize) -> Result<()> {
        if n < 2 || width == 0 {
            return Err(Error::Invalid("sample dimensions"));
        }
        if width > MAX_DIMENSION
            || n > self.trials
            || n > self.values / width
            || n > i32::MAX as usize
        {
            return Err(Error::Limit("Monte Carlo budget"));
        }
        Ok(())
    }
}

/// Requested coverage and work limits, shared by fixed and adaptive runs.
#[derive(Debug, Clone)]
pub struct Coverage {
    /// Probability strictly between zero and one.
    pub probability: Decimal,
    /// Maximum simulation size.
    pub limits: Limits,
}
impl Coverage {
    /// Start with the default trial and output limits.
    pub fn new(probability: Decimal) -> Result<Self> {
        let c = Self {
            probability,
            limits: Limits::default(),
        };
        c.ratio()?;
        Ok(c)
    }
    fn ratio(&self) -> Result<(BigInt, BigInt)> {
        let scale = places(&self.probability)?;
        let a = scaled(&self.probability, scale)?;
        let b = pow(scale);
        if a <= BigInt::zero() || a >= b {
            return Err(Error::Invalid("coverage probability"));
        }
        Ok((a, b))
    }
    fn gap(&self, n: usize) -> Result<usize> {
        self.limits.check(n, 1)?;
        let (a, b) = self.ratio()?;
        let q = ((a * n * 2u8 + &b) / (b * 2u8))
            .to_usize()
            .ok_or(Error::Limit("interval"))?;
        if q == 0 || q >= n {
            return Err(Error::Invalid("unrepresentable interval"));
        }
        Ok(q)
    }
    fn batch(&self, options: Adaptive, minimum: usize, width: usize) -> Result<usize> {
        if options.max_batches < minimum || !(1..=2).contains(&options.digits) {
            return Err(Error::Invalid("adaptive budget or significant digits"));
        }
        let (a, b) = self.ratio()?;
        let tail = &b - a;
        let size = ((b * 100u8 + &tail - 1u8) / tail)
            .to_usize()
            .ok_or(Error::Limit("batch size"))?
            .max(10_000);
        self.limits.check(
            size.checked_mul(options.max_batches)
                .ok_or(Error::Limit("batch budget"))?,
            width,
        )?;
        Ok(size)
    }
}
/// Adaptive stopping settings. Exhaustion returns an explicit convergence flag.
#[derive(Clone, Copy, Debug)]
pub struct Adaptive {
    /// At least two scalar or eleven joint batches.
    pub max_batches: usize,
    /// One or two significant digits of standard uncertainty.
    pub digits: usize,
}

/// Empirical coverage interval selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interval {
    /// Probability-symmetric interval.
    Symmetric,
    /// First minimum-width interval in sorted order.
    Shortest,
}
/// Scalar propagation result.
#[derive(Debug, Clone)]
pub struct Scalar {
    /// Number of observations.
    pub trials: usize,
    /// Requested coverage probability.
    pub probability: Decimal,
    /// Interval selection rule.
    pub interval: Interval,
    /// Sample mean.
    pub estimate: Decimal,
    /// Sample standard deviation using n - 1.
    pub u: Decimal,
    /// Lower order statistic.
    pub lower: Decimal,
    /// Upper order statistic.
    pub upper: Decimal,
}
/// Pooled estimates and the final stopping decision.
#[derive(Debug)]
pub struct AdaptiveResult<T> {
    /// Statistics of all completed batches together.
    pub result: T,
    /// Completed batches.
    pub batches: usize,
    /// Whether all required statistics stabilized.
    pub converged: bool,
    /// One per output, followed for joint results by the eigenvalue and factor tolerances.
    pub tolerances: Vec<Decimal>,
}

fn pow(n: usize) -> BigInt {
    BigInt::from(10).pow(n as u32)
}
fn places(x: &Decimal) -> Result<usize> {
    let s = (-x.exponent()) as usize;
    if s > 256 {
        return Err(Error::Limit("Monte Carlo decimal scale"));
    }
    Ok(s)
}
pub(crate) fn scaled(x: &Decimal, scale: usize) -> Result<BigInt> {
    let v = x
        .coefficient()
        .to_string()
        .parse::<BigInt>()
        .map_err(|_| Error::Invalid("decimal"))?;
    Ok(v * pow(scale
        .checked_sub(places(x)?)
        .ok_or(Error::Invalid("decimal grid"))?))
}
pub(crate) fn scale_of<'a>(xs: impl Iterator<Item = &'a Decimal>) -> Result<usize> {
    xs.map(places).try_fold(0, |m, x| Ok(m.max(x?)))
}
// Nearest integer with ties to even. All denominators are positive.
pub(crate) fn divide(n: BigInt, d: &BigInt) -> BigInt {
    let v = n.abs();
    let mut q = &v / d;
    let r = (v % d) * 2u8;
    if r > *d || (r == *d && q.bit(0)) {
        q += 1
    }
    if n.is_negative() {
        -q
    } else {
        q
    }
}
pub(crate) fn root(n: BigInt, d: &BigInt) -> BigInt {
    let mut q = (&n / d).sqrt();
    let mid = (&q * 2u8 + 1u8).pow(2) * d;
    let four = n * 4u8;
    if four > mid || (four == mid && q.bit(0)) {
        q += 1
    }
    q
}

fn tolerance(u: &Decimal, digits: usize) -> Result<Decimal> {
    if u.is_zero() {
        return Ok(u.clone());
    }
    let s = places(u)?;
    let v = scaled(u, s)?;
    let mut len = v.to_string().len();
    if len > digits && divide(v, &pow(len - digits)) >= pow(digits) {
        len += 1
    }
    decimal(&(pow(len) * 5u8), s + digits + 1)
}
fn stable(stats: &[Vec<Decimal>], bounds: &[Decimal]) -> Result<bool> {
    let n = BigInt::from(stats.len());
    for (i, t) in bounds.iter().enumerate() {
        let scale = scale_of(stats.iter().map(|r| &r[i]).chain([t]))?;
        let mut sum = BigInt::zero();
        let mut sq = BigInt::zero();
        for row in stats {
            let x = scaled(&row[i], scale)?;
            sq += &x * &x;
            sum += x;
        }
        if (&n * sq - &sum * &sum) * 4u8 > scaled(t, scale)?.pow(2) * &n * &n * (&n - 1u8) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Evaluate an unordered sample without changing its order.
pub fn summarize(values: &[Decimal], coverage: &Coverage, interval: Interval) -> Result<Scalar> {
    let n = values.len();
    let gap = coverage.gap(n)?;
    let scale = scale_of(values.iter())?;
    let mut xs = values
        .iter()
        .map(|x| scaled(x, scale))
        .collect::<Result<Vec<_>>>()?;
    let sum: BigInt = xs.iter().sum();
    let squares: BigInt = xs.iter().map(|v| v * v).sum();
    xs.sort_unstable();
    let index = match interval {
        Interval::Symmetric => (n - gap - 1) / 2,
        Interval::Shortest => (0..n - gap).min_by_key(|&i| &xs[i + gap] - &xs[i]).unwrap(),
    };
    let m = BigInt::from(n);
    Ok(Scalar {
        trials: n,
        interval,
        probability: coverage.probability.clone(),
        estimate: decimal(&divide(&sum * pow(28), &m), scale + 28)?,
        u: decimal(
            &root((&m * squares - &sum * &sum) * pow(56), &(&m * (n - 1))),
            scale + 28,
        )?,
        lower: decimal(&xs[index], scale)?,
        upper: decimal(&xs[index + gap], scale)?,
    })
}

/// Evaluate a scalar model once per trial on a continuous stream.
pub fn propagate(
    trials: usize,
    coverage: &Coverage,
    interval: Interval,
    mut model: impl FnMut() -> Result<Decimal>,
) -> Result<Scalar> {
    coverage.gap(trials)?;
    let values = (0..trials).map(|_| model()).collect::<Result<Vec<_>>>()?;
    summarize(&values, coverage, interval)
}

/// Monitor the batch mean, standard uncertainty and both endpoints.
pub fn adaptive(
    options: Adaptive,
    coverage: &Coverage,
    interval: Interval,
    model: impl FnMut() -> Result<Decimal>,
) -> Result<AdaptiveResult<Scalar>> {
    adaptive_scalar(options, coverage, interval, false, model)
}

fn adaptive_scalar(
    options: Adaptive,
    coverage: &Coverage,
    interval: Interval,
    validation: bool,
    mut model: impl FnMut() -> Result<Decimal>,
) -> Result<AdaptiveResult<Scalar>> {
    let size = coverage.batch(options, 2, 1)?;
    coverage.gap(size)?;
    let mut values = Vec::new();
    let mut stats = Vec::new();
    for batches in 1..=options.max_batches {
        let start = values.len();
        for _ in 0..size {
            values.push(model()?)
        }
        let b = summarize(&values[start..], coverage, interval)?;
        stats.push(vec![b.estimate, b.u, b.lower, b.upper]);
        if batches < 2 {
            continue;
        }
        let result = summarize(&values, coverage, interval)?;
        let mut delta = tolerance(&result.u, options.digits)?;
        if validation {
            // JCGM 101 section 8.2 tightens only the simulation stopping test.
            delta = multiply(&delta, &crate::parse_decimal("0.2")?)?;
        }
        let converged = stable(&stats, &vec![delta.clone(); 4])?;
        if converged || batches == options.max_batches {
            return Ok(AdaptiveResult {
                result,
                batches,
                converged,
                tolerances: vec![delta],
            });
        }
    }
    unreachable!()
}
