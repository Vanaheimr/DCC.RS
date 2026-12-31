//! Variance attribution and exact Welch–Satterthwaite ratios.
use super::*;
use crate::monte_carlo::divide;
use num_traits::Signed;

/// Degrees of freedom for one component or the combined uncertainty.
#[derive(Clone, Debug)]
pub enum Degrees {
    /// Finite value, potentially fractional.
    Finite(Decimal),
    /// Known variance.
    Infinite,
}
impl Degrees {
    pub(super) fn scaled(&self) -> Result<Option<BigInt>> {
        let Self::Finite(d) = self else {
            return Ok(None);
        };
        if !(-28..=0).contains(&d.exponent())
            || d.compare_quantity(&Decimal::from_int(1)?).is_lt()
            || d.compare_quantity(&Decimal::parse("1e28")?).is_gt()
        {
            return Err(Error::Invalid("degrees of freedom"));
        }
        Ok(Some(crate::monte_carlo::scaled(d, 28)?))
    }
}
/// Coverage selection for a two-sided interval.
#[derive(Debug)]
pub struct BudgetCoverage {
    /// Requested central probability.
    pub probability: Decimal,
    /// Degrees in the original component order.
    pub degrees: Vec<Degrees>,
    /// Effective degrees, rounded for display only.
    pub effective: Degrees,
    /// Exact integer floor used for the quantile, or infinity.
    pub table: Degrees,
}
/// Component at a single input coordinate.
#[derive(Debug)]
pub struct Contribution {
    /// Signed derivative.
    pub sensitivity: Decimal,
    /// Marginal input standard uncertainty.
    pub standard: Decimal,
    /// Signed product of sensitivity and marginal standard uncertainty.
    pub signed: Decimal,
    /// Variance before allocating cross terms.
    pub diagonal: Decimal,
    /// Diagonal plus half of each incident cross term.
    pub allocated: Decimal,
    /// Signed share of the total, absent at zero variance.
    pub fraction: Option<Decimal>,
}
/// One nonzero off-diagonal covariance, counted once.
#[derive(Debug)]
pub struct Pair {
    /// First zero-based input index.
    pub first: usize,
    /// Second zero-based input index.
    pub second: usize,
    /// Input covariance.
    pub covariance: Decimal,
    /// Normalized covariance.
    pub correlation: Decimal,
    /// Twice the covariance times both sensitivities.
    pub cross: Decimal,
}
/// One output with its component and pairwise uncertainty contributions.
#[derive(Debug)]
pub struct Budget {
    /// GUM propagation at the selected factor.
    pub result: GumResult,
    /// Input contributions in model order.
    pub inputs: Vec<Contribution>,
    /// All nonzero input covariances.
    pub pairs: Vec<Pair>,
    /// Present for a probability-based budget.
    pub coverage: Option<BudgetCoverage>,
}
impl DccGum {
    /// Attribute variance at a given expansion factor, allowing correlated inputs.
    pub fn budget(&self, c: &[Decimal], k: &Decimal) -> Result<Budget> {
        let result = self.propagate(c, k)?;
        let w = c.iter().map(lift).collect::<Result<Vec<_>>>()?;
        let mut inputs = Vec::new();
        let mut pairs = Vec::new();
        let variance = crate::monte_carlo::scaled(&result.variance, 140)?;
        let s = grid();
        for (i, column) in self.matrix.iter().enumerate() {
            let diagonal = &column[i] * &w[i] * &w[i];
            let allocated = &w[i] * dot(column, &w);
            let signed = root(&diagonal, &s)?;
            inputs.push(Contribution {
                sensitivity: c[i].clone(),
                standard: root(&(&column[i] * &s * &s), &s)?,
                signed: if w[i].is_negative() {
                    Decimal::from_int(0)?.checked_sub(&signed)?
                } else {
                    signed
                },
                diagonal: decimal(&diagonal, 140)?,
                allocated: decimal(&allocated, 140)?,
                fraction: if variance.is_zero() {
                    None
                } else {
                    Some(decimal(&divide(&allocated * &s, &variance), 28)?)
                },
            });
            for (j, a) in column
                .iter()
                .enumerate()
                .skip(i + 1)
                .filter(|(_, a)| !a.is_zero())
            {
                let magnitude =
                    crate::monte_carlo::root((a * &s).pow(2), &(&column[i] * &self.matrix[j][j]));
                pairs.push(Pair {
                    first: i,
                    second: j,
                    covariance: decimal(a, 84)?,
                    correlation: decimal(
                        &if a.is_negative() {
                            -magnitude
                        } else {
                            magnitude
                        },
                        28,
                    )?,
                    cross: decimal(&(2u8 * &w[i] * &w[j] * a), 140)?,
                });
            }
        }
        Ok(Budget {
            result,
            inputs,
            pairs,
            coverage: None,
        })
    }

    /// Select a two-sided coverage factor. With finite active components
    /// Welch–Satterthwaite requires vanishing active cross terms.
    pub fn budget_for_probability(
        &self,
        c: &[Decimal],
        degrees: &[Degrees],
        p: &Decimal,
    ) -> Result<Budget> {
        if degrees.len() != c.len() {
            return Err(Error::Invalid("degrees count"));
        }
        let mut b = self.budget(c, &Decimal::from_int(1)?)?;
        let total = crate::monte_carlo::scaled(&b.result.variance, 140)?;
        if total.is_zero() {
            return Err(Error::Invalid("zero output variance"));
        }
        // Keep a rational sum on the variance grid squared. The displayed
        // effective degrees can round up across the next integer boundary.
        let (mut num, mut den) = (BigInt::zero(), BigInt::one());
        for (input, d) in b.inputs.iter().zip(degrees) {
            if let Some(df) = d.scaled()? {
                let v = crate::monte_carlo::scaled(&input.diagonal, 140)?;
                if !v.is_zero() {
                    num = num * &df + v.pow(2) * grid() * &den;
                    den *= df;
                }
            }
        }
        let (effective, table, n) = if num.is_zero() {
            (Degrees::Infinite, Degrees::Infinite, BigInt::zero())
        } else {
            if b.pairs.iter().any(|pair| !pair.cross.is_zero()) {
                return Err(Error::Invalid("dependent active contributions"));
            }
            let numerator = total.pow(2) * den;
            let n = &numerator / &num;
            (
                Degrees::Finite(decimal(&divide(numerator * grid(), &num), 28)?),
                Degrees::Finite(decimal(&n, 0)?),
                n,
            )
        };
        b.result = self.propagate(c, &student::quantile(p, &n)?)?;
        b.coverage = Some(BudgetCoverage {
            degrees: degrees.to_vec(),
            probability: p.clone(),
            effective,
            table,
        });
        Ok(b)
    }
}
