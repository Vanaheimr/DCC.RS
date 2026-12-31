use super::*;

/// Exact product of model inputs without intermediate rounding.
pub fn multiply(a: &Decimal, b: &Decimal) -> Result<Decimal> {
    let x = places(a)?;
    let y = places(b)?;
    decimal(&(scaled(a, x)? * scaled(b, y)?), x + y)
}

/// Seeded SplitMix64 simulation stream. Never use for key generation.
pub struct Sampler {
    state: u64,
    spare: Option<BigInt>,
}
impl Sampler {
    /// Start a reproducible simulation stream.
    pub fn new(seed: u64) -> Self {
        Self {
            state: seed,
            spare: None,
        }
    }
    fn word(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e3779b97f4a7c15);
        let mut x = self.state;
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
        x ^ (x >> 31)
    }
    fn fraction(&mut self) -> BigInt {
        ((BigInt::from(self.word()) * 2u8 + 1u8) * pow(24)) >> 65usize
    }
    /// Uniform variate strictly inside (0,1).
    pub fn uniform(&mut self) -> Result<Decimal> {
        decimal(&self.fraction(), 24)
    }
    /// Uniform distribution on the given interval.
    pub fn rectangular(&mut self, low: &Decimal, high: &Decimal) -> Result<Decimal> {
        self.bounded(low, high, false)
    }
    /// Symmetric triangular distribution on the given interval.
    pub fn triangular(&mut self, low: &Decimal, high: &Decimal) -> Result<Decimal> {
        self.bounded(low, high, true)
    }
    fn bounded(&mut self, low: &Decimal, high: &Decimal, triangle: bool) -> Result<Decimal> {
        let s = places(low)?.max(places(high)?);
        let a = scaled(low, s)?;
        let width = scaled(high, s)? - &a;
        if width.is_negative() {
            return Err(Error::Invalid("reversed limits"));
        }
        let (u, p) = if triangle {
            ((self.fraction() + self.fraction()) * 5u8, 25)
        } else {
            (self.fraction(), 24)
        };
        decimal(&(a * pow(p) + width * u), s + p)
    }
    // Marsaglia polar method. Retain the spare across model and batch boundaries.
    fn standard(&mut self) -> BigInt {
        if let Some(z) = self.spare.take() {
            return z;
        }
        let word = BigInt::one() << 64usize;
        loop {
            let x = BigInt::from(self.word()) * 2u8 + 1u8 - &word;
            let y = BigInt::from(self.word()) * 2u8 + 1u8 - &word;
            let radius = &x * &x + &y * &y;
            if radius >= &word * &word {
                continue;
            }
            let factor = negative_log(&radius) * 2u8 * pow(12);
            let z = |v: &BigInt| v.signum() * root(v * v * &factor, &radius);
            self.spare = Some(z(&y));
            return z(&x);
        }
    }
    /// Gaussian draw with a nonnegative standard uncertainty.
    pub fn normal(&mut self, mean: &Decimal, u: &Decimal) -> Result<Decimal> {
        if u.is_negative() {
            return Err(Error::Invalid("negative standard uncertainty"));
        }
        let s = places(mean)?.max(places(u)? + 24);
        decimal(
            &(scaled(mean, s)? + scaled(u, s - 24)? * self.standard()),
            s,
        )
    }
}

// -ln(radius/2^128), with 36 fractional places. Range reduction keeps
// the argument of the odd atanh series below 1/3.
fn negative_log(radius: &BigInt) -> BigInt {
    let bits = radius.bits() as usize;
    let high = BigInt::one() << bits;
    let precision = pow(36);
    let mut term = (&high - radius) * &precision / (&high + radius);
    let square = &term * &term / &precision;
    let mut sum = BigInt::zero();
    let mut j = 1u32;
    while !term.is_zero() {
        sum += &term / j;
        term = term * &square / &precision;
        j += 2;
    }
    sum * 2u8 + BigInt::from(693147180559945309417232121458176568u128) * (128 - bits)
}

/// Pre-factored correlated normal input distribution, including singular matrices.
pub struct Gaussian {
    means: Vec<Decimal>,
    lower: Vec<Vec<BigInt>>,
    scale: usize,
}
impl Gaussian {
    /// Validate and factor covariance in the caller's coordinate units.
    pub fn new(means: Vec<Decimal>, covariance: &[Vec<Decimal>]) -> Result<Self> {
        let n = means.len();
        if n > MAX_DIMENSION {
            return Err(Error::Limit("Gaussian dimension"));
        }
        if n == 0 || covariance.len() != n || covariance.iter().any(|r| r.len() != n) {
            return Err(Error::Invalid("covariance dimensions"));
        }
        let scale = scale_of(covariance.iter().flatten())?.max(28);
        let mut m = covariance
            .iter()
            .map(|r| r.iter().map(|v| scaled(v, scale)).collect())
            .collect::<Result<Vec<Vec<_>>>>()?;
        crate::gum::factor(&mut m)?;
        let mut lower = vec![vec![BigInt::zero(); n]; n];
        let mut previous = BigInt::one();
        for (j, col) in m.iter().enumerate() {
            let pivot = &col[j];
            if pivot.is_zero() {
                continue;
            }
            for (row, x) in lower.iter_mut().zip(col).skip(j) {
                row[j] = x.signum() * root(x * x * pow(scale), &(&previous * pivot));
            }
            previous = pivot.clone();
        }
        Ok(Self {
            means,
            lower,
            scale,
        })
    }
    /// Draw all coordinates from a single independent normal vector.
    pub fn draw(&self, random: &mut Sampler) -> Result<Vec<Decimal>> {
        let z: Vec<_> = self.means.iter().map(|_| random.standard()).collect();
        self.means
            .iter()
            .zip(&self.lower)
            .map(|(mean, row)| {
                let offset = row.iter().zip(&z).map(|(a, b)| a * b).sum();
                Ok(mean.checked_add(&decimal(&offset, self.scale + 24)?)?)
            })
            .collect()
    }
}
