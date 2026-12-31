//! Fixed-point normal probabilities and process integration. All divisions
//! inside the integral truncate at guard precision. Round only the final report.
use super::Bounds;
use num_bigint::BigInt;
use num_traits::Zero;
use std::{collections::BTreeSet, sync::LazyLock};

static SCALE: LazyLock<BigInt> = LazyLock::new(|| BigInt::from(10).pow(72));
static EDGE: LazyLock<BigInt> = LazyLock::new(|| scale() * 12u8);
static DENSITY: LazyLock<BigInt> = LazyLock::new(|| {
    "398942280401432677939946059934381868475858631164934657665925829670657926"
        .parse()
        .unwrap()
});
pub(super) fn scale() -> &'static BigInt {
    &SCALE
}

// Taylor series for the normal density, optionally integrated from zero.
// For |z| <= 12 cancellation costs at most 32 of the 72 decimal places.
fn series(z: &BigInt, integrated: bool) -> BigInt {
    let s = scale();
    let exponent = -(z * z) / (s * 2u8);
    let mut term = s.clone();
    let mut sum = term.clone();
    for i in 1u32.. {
        term = term * &exponent / (s * i);
        if term.is_zero() {
            break;
        }
        if integrated {
            sum += &term / (2 * i + 1)
        } else {
            sum += &term
        }
    }
    sum * &*DENSITY / s
}

fn cdf(z: BigInt) -> BigInt {
    let s = scale();
    if z <= -&*EDGE {
        return BigInt::zero();
    }
    if z >= *EDGE {
        return s.clone();
    }
    s / 2u8 + &z * series(&z, true) / s
}

pub(super) fn mass(t: &Bounds, mean: &BigInt, u: &BigInt) -> BigInt {
    if u.is_zero() {
        return if t.contains(mean) {
            scale().clone()
        } else {
            BigInt::zero()
        };
    }
    let cumulative = |edge: &BigInt| cdf((edge - mean) * scale() / u);
    t.upper.as_ref().map_or_else(|| scale().clone(), cumulative)
        - t.lower.as_ref().map_or_else(BigInt::zero, cumulative)
}

// Positive half of the 16-point Gauss-Legendre rule in units of 10^-29.
const RULE: [(u128, u128); 8] = [
    (9501250983763744018531933542, 18945061045506849628539672321),
    (28160355077925891323046050146, 18260341504492358886676366797),
    (45801677765722738634241944298, 16915651939500253818931207903),
    (61787624440264374844667176405, 14959598881657673208150173055),
    (75540440835500303389510119485, 12462897125553387205247628219),
    (86563120238783174388046789771, 9515851168249278480992510760),
    (94457502307323257607798841553, 6225352393864789286284383699),
    (98940093499164993259615417345, 2715245941175409485178057246),
];

pub(super) fn risks(
    t: &Bounds,
    a: &Bounds,
    mean: &BigInt,
    process: &BigInt,
    measurement: &BigInt,
    bias: &BigInt,
) -> (BigInt, BigInt) {
    let s = scale();
    let observed = mean + bias;
    if process.is_zero() {
        let pa = mass(a, &observed, measurement);
        return if t.contains(mean) {
            (BigInt::zero(), s - pa)
        } else {
            (pa, BigInt::zero())
        };
    }
    // Integrate over standardized true values. Split at tolerance edges
    // and around every measurement transition even when measurement << process.
    let mut cuts = BTreeSet::new();
    for i in (-12..=12).step_by(2) {
        cuts.insert(s * i);
        for edge in [&a.lower, &a.upper].into_iter().flatten() {
            cuts.insert((edge - &observed + measurement * i) * s / process);
        }
    }
    for edge in [&t.lower, &t.upper].into_iter().flatten() {
        cuts.insert((edge - mean) * s / process);
    }
    let grid = BigInt::from(10).pow(29);
    let mut consumer = BigInt::zero();
    let mut producer = BigInt::zero();
    let t = t.scaled(s);
    let a = a.scaled(s);
    let noise = measurement * s;
    let offset = observed * s;
    let mut left = -&*EDGE;
    for right in cuts {
        if right <= left || right > *EDGE {
            continue;
        }
        let center = (&right + &left) / 2u8;
        let half = (&right - &left) / 2u8;
        let conforms = t.contains(&(mean * s + process * &center));
        let integrand = |z: BigInt| {
            let pa = mass(&a, &(&offset + process * &z), &noise);
            let error = if conforms { s - pa } else { pa };
            series(&z, false) * error / s
        };
        let mut sum = BigInt::zero();
        for (x, w) in RULE {
            let dx = &half * x / &grid;
            sum += (integrand(&center - &dx) + integrand(&center + dx)) * w;
        }
        let area = sum * half / (&grid * s);
        if conforms {
            producer += area
        } else {
            consumer += area
        }
        left = right;
    }
    (consumer, producer)
}
