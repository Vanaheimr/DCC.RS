//! Central Student probabilities on a decimal grid, including the Gaussian limit.
use super::{decimal, grid, lift, Decimal, Degrees, Error, Result};
use num_bigint::BigInt;
use num_traits::{One, Zero};
use std::sync::LazyLock;

fn pow(n: u32) -> BigInt {
    BigInt::from(10).pow(n)
}
static SCALE: LazyLock<BigInt> = LazyLock::new(|| pow(108));
static PI: LazyLock<BigInt> = LazyLock::new(|| {
    "3141592653589793238462643383279502884197169399375105820974944592307816406286"
        .parse::<BigInt>()
        .unwrap()
        * pow(33)
});

// Apply the half-angle identity after range reduction so |y| <= sqrt(2)-1.
fn atan(x: BigInt) -> BigInt {
    let s = &*SCALE;
    if &x > s {
        return &*PI / 2u8 - atan(s * s / x);
    }
    let y = &x * s / (s + (s * s + &x * &x).sqrt());
    let mut term = y.clone();
    let mut sum = BigInt::zero();
    let square = s * s;
    let numerator = -(&y * &y);
    for i in (1u32..).step_by(2) {
        if term.is_zero() {
            break;
        }
        sum += &term / i;
        term = term * &numerator / &square;
    }
    sum * 2u8
}

// Integrate cos(theta)^(n-1) by parts after x = sqrt(n) tan(theta).
fn central(x: &BigInt, n: u32) -> BigInt {
    let s = &*SCALE;
    let square = s * s * n;
    let d = &square + x * x;
    let odd = !n.is_multiple_of(2);
    let root = square.sqrt();
    let mut term = if odd {
        x * &root * s / &d
    } else {
        x * s / d.sqrt()
    };
    let mut sum = if odd {
        atan(x * s / root)
    } else {
        term.clone()
    };
    if odd && n >= 3 {
        sum += &term
    }
    for i in (if odd { 3 } else { 2 }..n).step_by(2) {
        term = term * (i - 1) * &square / (&d * i);
        sum += &term;
    }
    if odd {
        sum * 2u8 * s / &*PI
    } else {
        sum
    }
}

// For n >= 512 the binomial series converges throughout [0,14]. At n=0
// use the exponential series for the normal density. Normalize at 14.
fn integral(x: &BigInt, n: &BigInt) -> BigInt {
    let s = &*SCALE;
    let mut term = s.clone();
    let mut sum = term.clone();
    let den = if n.is_zero() {
        s * s * 2u8
    } else {
        s * s * n * 2u8
    };
    let square = -(x * x);
    for i in 1u32.. {
        term *= &square;
        if !n.is_zero() {
            term *= n + (2 * i - 1)
        }
        term /= &den * i;
        if term.is_zero() {
            break;
        }
        sum += &term / (2 * i + 1);
    }
    x * sum / s
}

/// Two-sided coverage factor, rounded to 16 fractional places. Finite
/// degrees are truncated before inversion. Use Infinite for a normal law.
pub fn student_factor(probability: &Decimal, degrees: &Degrees) -> Result<Decimal> {
    let n = degrees.scaled()?.map_or_else(BigInt::zero, |d| d / grid());
    quantile(probability, &n)
}
pub(super) fn quantile(probability: &Decimal, n: &BigInt) -> Result<Decimal> {
    let p = lift(probability)?;
    if p < pow(16) || p > grid() - pow(16) {
        return Err(Error::Invalid("central probability"));
    }
    let s = &*SCALE;
    let small = u32::try_from(n).ok().filter(|x| (1..512).contains(x));
    let target = if small.is_some() {
        s * p / grid()
    } else {
        integral(&(s * 14u8), n) * p / grid()
    };
    let below = |x: BigInt| small.map_or_else(|| integral(&x, n), |d| central(&x, d)) < target;
    let step = pow(92);
    let mut lo = BigInt::zero();
    let mut hi = pow(16);
    while below(&hi * &step) {
        if hi >= pow(28) {
            return Err(Error::Invalid("coverage factor range"));
        }
        hi *= 2u8;
    }
    while &hi - &lo > BigInt::one() {
        let mid = (&lo + &hi) / 2u8;
        if below(&mid * &step) {
            lo = mid
        } else {
            hi = mid
        }
    }
    decimal(
        if below((&lo + &hi) * step / 2u8) {
            &hi
        } else {
            &lo
        },
        16,
    )
}
