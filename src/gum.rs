//! First-order GUM propagation in the caller's coordinate units.
//!
//! Each input decimal is lifted onto an integer grid S = 10^28. The covariance
//! is stored over S^3, so signed products in J U J^T sum exactly over S^5.
mod budget;
mod student;
use crate::reading::parse_unit;
use crate::{Decimal, Error, Result};
pub use budget::{Budget, BudgetCoverage, Contribution, Degrees, Pair};
use num_bigint::{BigInt, Sign};
use num_traits::{One, Zero};
pub use student::student_factor;

/// Maximum number of input or output coordinates.
pub const MAX_DIMENSION: usize = 64;
type Matrix = Vec<Vec<BigInt>>;

/// Uncertainty of one output at a caller-supplied positive coverage factor.
#[derive(Debug, Clone)]
pub struct GumResult {
    /// Exact output variance.
    pub variance: Decimal,
    /// Positive square root of the variance, or zero.
    pub standard_uncertainty: Decimal,
    /// Square root after applying the squared coverage factor.
    pub expanded_uncertainty: Decimal,
    /// Stated expansion factor, without an inferred coverage probability.
    pub coverage_factor: Decimal,
}

/// Outputs and the entire propagated covariance, in Jacobian row order.
#[derive(Debug, Clone)]
pub struct GumOutputs {
    /// One uncertainty per row.
    pub outputs: Vec<GumResult>,
    /// Exact cross-covariances including the diagonal.
    pub covariance: Vec<Vec<Decimal>>,
}

/// Validated, immutable GUM input covariance.
#[derive(Debug, Clone)]
pub struct DccGum {
    matrix: Matrix,
}

pub(crate) fn grid() -> BigInt {
    BigInt::from(10).pow(28)
}

pub(crate) fn lift(x: &Decimal) -> Result<BigInt> {
    let digits = x.coefficient().to_string();
    if digits.trim_start_matches('-').len() > 29 || !(-28..=0).contains(&x.exponent()) {
        return Err(Error::Limit("GUM precision"));
    }
    let coefficient = digits
        .parse::<BigInt>()
        .map_err(|_| Error::Invalid("decimal"))?;
    Ok(coefficient * BigInt::from(10).pow((28 + x.exponent()) as u32))
}

pub(crate) fn decimal(n: &BigInt, scale: usize) -> Result<Decimal> {
    if n.is_zero() {
        return Ok(Decimal::from_int(0)?);
    }
    let digits = n.to_string();
    let trimmed = digits.trim_end_matches('0');
    let zeros = (digits.len() - trimmed.len()).min(scale);
    Ok(Decimal::parse(&format!(
        "{}e-{}",
        &digits[..digits.len() - zeros],
        scale - zeros
    ))?)
}

// Both roots are evaluated independently. The S^7 denominator has an
// integral square root 10^98. Keep another 32 decimal places for tiny inputs.
fn root(moment: &BigInt, k: &BigInt) -> Result<Decimal> {
    if moment.sign() == Sign::Minus {
        return Err(Error::Invalid("negative variance"));
    }
    let square = moment * k * k * BigInt::from(10).pow(64);
    let mut floor = square.sqrt();
    if square > &floor * &floor + &floor {
        floor += 1;
    }
    decimal(&floor, 130)
}

fn dimension(n: usize) -> Result<()> {
    match n {
        0 => Err(Error::Invalid("empty matrix")),
        1..=MAX_DIMENSION => Ok(()),
        _ => Err(Error::Limit("matrix dimension")),
    }
}

fn rows(input: &[Vec<Decimal>], width: usize) -> Result<Matrix> {
    dimension(input.len())?;
    if input.iter().any(|r| r.len() != width) {
        return Err(Error::Invalid("matrix dimensions"));
    }
    input.iter().map(|r| r.iter().map(lift).collect()).collect()
}

// Fraction-free symmetric elimination. A zero pivot in a PSD matrix must
// have a zero residual row. Skipping it permits singular covariances.
pub(crate) fn validate(matrix: &Matrix) -> Result<()> {
    factor(&mut matrix.clone()).map(|_| ())
}

// Keep upper pivot rows for subsequent Gaussian sampling and joint distances.
pub(crate) fn factor(residual: &mut Matrix) -> Result<usize> {
    let n = residual.len();
    let mut rank = 0;
    for (k, row) in residual.iter().enumerate() {
        if (0..k).any(|j| row[j] != residual[j][k]) {
            return Err(Error::Invalid("asymmetric covariance"));
        }
    }
    let mut previous = BigInt::one();
    for k in 0..n {
        let pivot = residual[k][k].clone();
        if pivot.sign() == Sign::Minus {
            return Err(Error::Invalid("indefinite covariance"));
        }
        if pivot.is_zero() {
            if residual[k][k + 1..].iter().any(|x| !x.is_zero()) {
                return Err(Error::Invalid("nonzero covariance at zero pivot"));
            }
            continue;
        }
        for i in k + 1..n {
            for j in i..n {
                residual[i][j] =
                    (&pivot * &residual[i][j] - &residual[k][i] * &residual[k][j]) / &previous;
            }
        }
        previous = pivot;
        rank += 1;
    }
    Ok(rank)
}

fn dot(x: &[BigInt], y: &[BigInt]) -> BigInt {
    x.iter().zip(y).map(|(a, b)| a * b).sum()
}

// Normalize simple SI products without treating prefixes as interchangeable.
// The order of factors is immaterial. A square expands into two identical terms.
pub(crate) fn factors(text: &str) -> Result<Vec<String>> {
    if text == "\\one" {
        return Ok(Vec::new());
    }
    if text.len() > 128 {
        return Err(Error::Limit("covariance unit"));
    }
    if let Some(base) = text.strip_suffix("\\tothe{2}") {
        parse_unit(base)?;
        return Ok(vec![base.to_owned(), base.to_owned()]);
    }
    for (offset, _) in text.match_indices('\\').skip(1) {
        let (a, b) = text.split_at(offset);
        if parse_unit(a).is_ok() && parse_unit(b).is_ok() {
            let mut pair = vec![a.to_owned(), b.to_owned()];
            pair.sort();
            return Ok(pair);
        }
    }
    parse_unit(text)?;
    Ok(vec![text.to_owned()])
}

impl DccGum {
    /// Validate covariance units as products of two simple (possibly prefixed)
    /// coordinates. Unit conversion is not inferred.
    pub fn from_covariance_with_units(
        covariance: &[Vec<Decimal>],
        units: &[Vec<String>],
    ) -> Result<Self> {
        let n = covariance.len();
        dimension(n)?;
        if units.len() != n || units.iter().any(|r| r.len() != n) {
            return Err(Error::Invalid("unit matrix dimensions"));
        }
        let mut coordinates = Vec::with_capacity(n);
        for (i, row) in units.iter().enumerate() {
            let diagonal = factors(&row[i])?;
            match diagonal.as_slice() {
                [] => coordinates.push(None),
                [a, b] if a == b => coordinates.push(Some(a.clone())),
                _ => return Err(Error::Invalid("diagonal variance unit")),
            }
        }
        for (i, row) in units.iter().enumerate() {
            for (j, unit) in row.iter().enumerate() {
                let mut expected =
                    Vec::from_iter(coordinates[i].iter().chain(&coordinates[j]).cloned());
                expected.sort();
                if factors(unit)? != expected {
                    return Err(Error::Invalid("covariance unit mismatch"));
                }
            }
        }
        Self::from_covariance(covariance)
    }
    /// Use a symmetric PSD matrix whose entries are already in consistent units.
    pub fn from_covariance(covariance: &[Vec<Decimal>]) -> Result<Self> {
        let mut matrix = rows(covariance, covariance.len())?;
        validate(&matrix)?;
        let scale = grid().pow(2);
        for x in matrix.iter_mut().flatten() {
            *x *= &scale;
        }
        Ok(Self { matrix })
    }

    /// Form diag(u) R diag(u), validating R before any zero uncertainty masks a defect.
    pub fn from_correlations(u: &[Decimal], correlations: &[Vec<Decimal>]) -> Result<Self> {
        dimension(u.len())?;
        if correlations.len() != u.len() || u.iter().any(Decimal::is_negative) {
            return Err(Error::Invalid("uncertainties"));
        }
        let mut matrix = rows(correlations, u.len())?;
        let one = grid();
        if matrix.iter().enumerate().any(|(i, row)| row[i] != one) {
            return Err(Error::Invalid("correlation diagonal"));
        }
        validate(&matrix)?;
        let u = u.iter().map(lift).collect::<Result<Vec<_>>>()?;
        for (i, row) in matrix.iter_mut().enumerate() {
            for (j, x) in row.iter_mut().enumerate() {
                *x *= &u[i] * &u[j];
            }
        }
        Ok(Self { matrix })
    }

    /// Propagate one row of signed sensitivity coefficients.
    pub fn propagate(&self, sensitivities: &[Decimal], k: &Decimal) -> Result<GumResult> {
        if sensitivities.len() != self.matrix.len() {
            return Err(Error::Invalid("sensitivity count"));
        }
        let mut joint = self.propagate_many(&[sensitivities.to_vec()], k)?;
        Ok(joint.outputs.remove(0))
    }

    /// Propagate a Jacobian as J U J^T, including signed cross-covariances.
    pub fn propagate_many(&self, jacobian: &[Vec<Decimal>], k: &Decimal) -> Result<GumOutputs> {
        if !k.is_positive() {
            return Err(Error::Invalid("coverage factor"));
        }
        let factor = lift(k)?;
        let rows = rows(jacobian, self.matrix.len())?;
        let mut outputs = Vec::with_capacity(rows.len());
        let mut covariance = Vec::with_capacity(rows.len());
        for (i, row) in rows.iter().enumerate() {
            let weighted: Vec<_> = self.matrix.iter().map(|column| dot(column, row)).collect();
            let moments: Vec<_> = rows.iter().map(|r| dot(&weighted, r)).collect();
            let values = moments
                .iter()
                .map(|m| decimal(m, 140))
                .collect::<Result<Vec<_>>>()?;
            outputs.push(GumResult {
                variance: values[i].clone(),
                standard_uncertainty: root(&moments[i], &grid())?,
                expanded_uncertainty: root(&moments[i], &factor)?,
                coverage_factor: k.clone(),
            });
            covariance.push(values);
        }
        Ok(GumOutputs {
            outputs,
            covariance,
        })
    }
}
