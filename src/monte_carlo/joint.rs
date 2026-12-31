use super::*;
use std::collections::BTreeMap;

/// Joint coverage region in output coordinates.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Region {
    /// Maximum absolute marginal standardized residual.
    Rectangular,
    /// Mahalanobis norm on the affine support.
    Ellipsoidal,
}
/// Joint propagation result in output order.
#[derive(Debug)]
pub struct Joint {
    /// Number of observation vectors.
    pub trials: usize,
    /// Requested coverage probability.
    pub probability: Decimal,
    /// Selected region shape.
    pub region: Region,
    /// Marginal sample means.
    pub estimates: Vec<Decimal>,
    /// Marginal sample standard deviations.
    pub u: Vec<Decimal>,
    /// Unbiased sample covariance.
    pub covariance: Vec<Vec<Decimal>>,
    /// Correlation is undefined for constant coordinates.
    pub correlation: Vec<Vec<Option<Decimal>>>,
    /// Rank of the exact sample covariance.
    pub rank: usize,
    /// Empirical coverage factor.
    pub k: Decimal,
    /// Observations covered, including boundary ties.
    pub covered: usize,
}

fn width(rows: &[Vec<Decimal>], c: &Coverage) -> Result<usize> {
    let d = rows.first().map_or(0, Vec::len);
    c.limits.check(rows.len(), d)?;
    if d < 2 || rows.iter().any(|r| r.len() != d) {
        return Err(Error::Invalid("joint output dimension"));
    }
    Ok(d)
}

struct Ratio(BigInt, BigInt);
impl Ratio {
    fn compare(&self, rhs: &Self) -> std::cmp::Ordering {
        (&self.0 * &rhs.1).cmp(&(&self.1 * &rhs.0))
    }
}

// Fraction-free forward substitution. The scores share the factor (n-1)/n.
// Comparing rational scores before taking roots preserves exact boundary ties.
fn distance(mut x: Vec<BigInt>, matrix: &[Vec<BigInt>], diag: &[BigInt], region: Region) -> Ratio {
    let mut score = Ratio(BigInt::zero(), BigInt::one());
    for (j, col) in matrix.iter().enumerate() {
        let w = &x[j];
        if region == Region::Rectangular {
            let v = &diag[j];
            if !v.is_zero() && w * w * &score.1 > &score.0 * v {
                score = Ratio(w * w, v.clone())
            }
        } else {
            let pivot = &col[j];
            if pivot.is_zero() {
                continue;
            }
            let next = (pivot * &score.0 + w * w) / &score.1;
            let (left, right) = x.split_at_mut(j + 1);
            for (a, b) in right.iter_mut().zip(&col[j + 1..]) {
                *a = (pivot * &*a - &left[j] * b) / &score.1;
            }
            score = Ratio(next, pivot.clone());
        }
    }
    score
}

/// Estimate moments and a joint coverage region from paired trial rows.
pub fn summarize_many(rows: &[Vec<Decimal>], coverage: &Coverage, region: Region) -> Result<Joint> {
    let d = width(rows, coverage)?;
    let (a, b) = coverage.ratio()?;
    let n = rows.len();
    let scale = scale_of(rows.iter().flatten())?;
    let mut sums = vec![BigInt::zero(); d];
    let mut matrix = vec![sums.clone(); d];
    let grid = |r: &Vec<Decimal>| {
        r.iter()
            .map(|x| scaled(x, scale))
            .collect::<Result<Vec<_>>>()
    };
    for row in rows {
        let xs = grid(row)?;
        for (i, x) in xs.iter().enumerate() {
            sums[i] += x;
            for (cell, y) in matrix[i].iter_mut().zip(&xs) {
                *cell += x * y
            }
        }
    }
    for (row, x) in matrix.iter_mut().zip(&sums) {
        for (v, y) in row.iter_mut().zip(&sums) {
            *v = &*v * n - x * y
        }
    }
    let diag: Vec<_> = matrix
        .iter()
        .enumerate()
        .map(|(i, r)| r[i].clone())
        .collect();
    let divisor = BigInt::from(n) * (n - 1);
    let estimates = sums
        .iter()
        .map(|x| decimal(&divide(x * pow(28), &n.into()), scale + 28))
        .collect::<Result<_>>()?;
    let u = diag
        .iter()
        .map(|x| decimal(&root(x * pow(56), &divisor), scale + 28))
        .collect::<Result<_>>()?;
    let covariance = matrix
        .iter()
        .map(|r| {
            r.iter()
                .map(|x| decimal(&divide(x * pow(28), &divisor), 2 * scale + 28))
                .collect()
        })
        .collect::<Result<_>>()?;
    let correlation = matrix
        .iter()
        .zip(&diag)
        .map(|(r, v)| {
            r.iter()
                .zip(&diag)
                .map(|(x, w)| {
                    if v.is_zero() || w.is_zero() {
                        Ok(None)
                    } else {
                        decimal(&(x.signum() * root(x * x * pow(56), &(v * w))), 28).map(Some)
                    }
                })
                .collect()
        })
        .collect::<Result<_>>()?;
    let rank = crate::gum::factor(&mut matrix)?;
    let mut scores = Vec::with_capacity(n);
    for row in rows {
        let x = grid(row)?
            .into_iter()
            .zip(&sums)
            .map(|(x, s)| x * n - s)
            .collect();
        scores.push(distance(x, &matrix, &diag, region));
    }
    let index = ((a * n - 1u8) / b)
        .to_usize()
        .ok_or(Error::Limit("coverage index"))?;
    let (_, cut, above) = scores.select_nth_unstable_by(index, Ratio::compare);
    let covered = index + 1 + above.iter().filter(|x| x.compare(cut).is_eq()).count();
    let k = decimal(&root(&cut.0 * (n - 1) * pow(56), &(&cut.1 * n)), 28)?;
    Ok(Joint {
        trials: n,
        probability: coverage.probability.clone(),
        region,
        estimates,
        u,
        covariance,
        correlation,
        rank,
        k,
        covered,
    })
}

fn append(
    rows: &mut Vec<Vec<Decimal>>,
    size: usize,
    budget: usize,
    limits: Limits,
    mut draw: impl FnMut() -> Result<Vec<Decimal>>,
) -> Result<()> {
    limits.check(budget, 2)?;
    for _ in 0..size {
        let row = draw()?;
        if row.len() < 2 || rows.first().is_some_and(|x| x.len() != row.len()) {
            return Err(Error::Invalid("joint output dimension"));
        }
        if rows.is_empty() {
            limits.check(budget, row.len())?
        }
        rows.push(row);
    }
    Ok(())
}
/// Evaluate all outputs together once per trial.
pub fn propagate_many(
    trials: usize,
    coverage: &Coverage,
    region: Region,
    model: impl FnMut() -> Result<Vec<Decimal>>,
) -> Result<Joint> {
    coverage.ratio()?;
    let mut rows = Vec::new();
    append(&mut rows, trials, trials, coverage.limits, model)?;
    summarize_many(&rows, coverage, region)
}

// Bisect on positive semidefiniteness of lambda I - R. Power iteration
// can miss the leading eigenvector when initialized orthogonally to it.
fn largest(r: &Joint) -> Result<Decimal> {
    let mut low = BigInt::zero();
    let mut high = pow(28) * r.u.len();
    let m = r
        .correlation
        .iter()
        .map(|row| {
            row.iter()
                .map(|x| match x {
                    Some(v) => scaled(v, 28),
                    None => Ok(BigInt::zero()),
                })
                .collect()
        })
        .collect::<Result<Vec<Vec<_>>>>()?;
    while low < high {
        let mid = (&low + &high) / 2u8;
        let mut test = m
            .iter()
            .enumerate()
            .map(|(i, row)| {
                row.iter()
                    .enumerate()
                    .map(|(j, x)| if i == j { &mid - x } else { -x })
                    .collect()
            })
            .collect();
        if crate::gum::factor(&mut test).is_ok() {
            high = mid
        } else {
            low = mid + 1u8
        }
    }
    decimal(&low, 28)
}
/// Monitor estimates, uncertainties, largest correlation eigenvalue and coverage factor.
/// Rank-deficient pooled results never establish convergence.
pub fn adaptive_many(
    options: Adaptive,
    coverage: &Coverage,
    region: Region,
    mut model: impl FnMut() -> Result<Vec<Decimal>>,
) -> Result<AdaptiveResult<Joint>> {
    let size = coverage.batch(options, 11, 2)?;
    let mut rows = Vec::new();
    let mut stats = Vec::new();
    for batches in 1..=options.max_batches {
        let start = rows.len();
        append(
            &mut rows,
            size,
            size * options.max_batches,
            coverage.limits,
            &mut model,
        )?;
        let b = summarize_many(&rows[start..], coverage, region)?;
        let eigen = largest(&b)?;
        let mut metrics = b.estimates;
        metrics.extend(b.u);
        metrics.extend([eigen, b.k]);
        stats.push(metrics);
        if batches < 11 {
            continue;
        }
        let result = summarize_many(&rows, coverage, region)?;
        let tolerances = result
            .u
            .iter()
            .chain([&largest(&result)?, &result.k])
            .map(|v| tolerance(v, options.digits))
            .collect::<Result<Vec<_>>>()?;
        let mut bounds = tolerances[..result.u.len()].to_vec();
        bounds.extend_from_slice(&tolerances);
        let converged = result.rank == result.u.len() && stable(&stats, &bounds)?;
        if converged || batches == options.max_batches {
            return Ok(AdaptiveResult {
                result,
                batches,
                converged,
                tolerances,
            });
        }
    }
    unreachable!()
}

/// One occupied cell in a histogram.
#[derive(Debug)]
pub struct Cell {
    /// Zero-based bin index per coordinate.
    pub indices: Vec<usize>,
    /// Number of trials in the cell.
    pub count: usize,
}
/// Empirical region formed by the most populated equal-volume cells.
#[derive(Debug)]
pub struct Grid {
    /// Minimum along each coordinate.
    pub minimum: Vec<Decimal>,
    /// Maximum along each coordinate.
    pub maximum: Vec<Decimal>,
    /// Cells in descending count, ties resolved by first encounter.
    pub cells: Vec<Cell>,
    /// Total observations covered.
    pub covered: usize,
}
/// Sparse histogram approximation of a smallest joint coverage region.
pub fn smallest_region(rows: &[Vec<Decimal>], bins: usize, coverage: &Coverage) -> Result<Grid> {
    let d = width(rows, coverage)?;
    let (a, b) = coverage.ratio()?;
    if bins < 2 {
        return Err(Error::Invalid("histogram bin count"));
    }
    let mut minimum = rows[0].clone();
    let mut maximum = minimum.clone();
    let scale = scale_of(rows.iter().flatten())?;
    for row in rows {
        for (i, x) in row.iter().enumerate() {
            if x.compare_quantity(&minimum[i]).is_lt() {
                minimum[i] = x.clone()
            }
            if x.compare_quantity(&maximum[i]).is_gt() {
                maximum[i] = x.clone()
            }
        }
    }
    let mut cells = Vec::<Cell>::new();
    let mut occupied = BTreeMap::new();
    for row in rows {
        let mut indices = Vec::with_capacity(d);
        for (i, x) in row.iter().enumerate() {
            let lo = scaled(&minimum[i], scale)?;
            let span = scaled(&maximum[i], scale)? - &lo;
            indices.push(if span.is_zero() {
                0
            } else {
                ((scaled(x, scale)? - lo) * bins / span)
                    .to_usize()
                    .ok_or(Error::Limit("bin"))?
                    .min(bins - 1)
            });
        }
        let index = *occupied.entry(indices.clone()).or_insert_with(|| {
            cells.push(Cell { indices, count: 0 });
            cells.len() - 1
        });
        cells[index].count += 1;
    }
    cells.sort_by_key(|c| std::cmp::Reverse(c.count));
    let mut covered = 0;
    for i in 0..cells.len() {
        covered += cells[i].count;
        if &b * covered >= &a * rows.len() {
            cells.truncate(i + 1);
            break;
        }
    }
    Ok(Grid {
        minimum,
        maximum,
        cells,
        covered,
    })
}
