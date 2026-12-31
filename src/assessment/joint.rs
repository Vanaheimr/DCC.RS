//! Joint specific and global risk estimates. Never shuffle independent columns.
use super::{array, count, decisions::joint, limits, models::matrix, num, parse, row, text};
use crate::{
    gum::{decimal, factors, grid, lift, DccGum},
    monte_carlo::{divide, multiply, Gaussian, Sampler},
    Decimal, Error, Result,
};
use num_bigint::BigInt;
use serde_json::{json, Value};

fn probability(hits: usize, n: usize) -> Result<Decimal> {
    decimal(&divide(grid() * hits, &BigInt::from(n)), 28)
}

fn covariance(j: &Value, name: &str) -> Result<Vec<Vec<Decimal>>> {
    let c = matrix(&j[name])?;
    let units = array(&j["units"])?
        .iter()
        .map(|v| factors(text(v)?))
        .collect::<Result<Vec<_>>>()?;
    let products = array(&j["products"])?;
    if products.len() != units.len() || c.len() != units.len() {
        return Err(Error::Invalid("product dimensions"));
    }
    for (a, cells) in units.iter().zip(products) {
        let cells = array(cells)?;
        if cells.len() != units.len() {
            return Err(Error::Invalid("product dimensions"));
        }
        for (b, cell) in units.iter().zip(cells) {
            let mut expected = a.clone();
            expected.extend_from_slice(b);
            expected.sort();
            if factors(text(cell)?)? != expected {
                return Err(Error::Invalid("product unit"));
            }
        }
    }
    Ok(c)
}

/// Estimate joint risks for sample rows, paired observations or seeded Gaussian models.
/// Limits count both property and indication coordinates for global estimates.
pub fn assess_joint(settings: &str) -> Result<String> {
    let j = parse(settings)?;
    super::decisions::fields(
        &j,
        &[
            "kind",
            "units",
            "tolerance",
            "acceptance",
            "individual",
            "measured",
            "minimum",
            "samples",
            "pairs",
            "trials",
            "seed",
            "means",
            "products",
            "covariance",
            "errors",
            "bias",
            "correlations",
            "u",
            "maxTrials",
            "maxValues",
        ],
    )?;
    let rule = joint(&j)?;
    let kind = text(&j["kind"])?;
    let dim = array(&j["units"])?.len();
    let global = matches!(kind, "pairs" | "process");
    let n = match kind {
        "pairs" | "samples" => array(&j[kind])?.len(),
        "normal" | "correlated" | "process" => count(&j["trials"])?,
        _ => return Err(Error::Invalid("joint model")),
    };
    let l = limits(&j)?;
    if n == 0 {
        return Err(Error::Invalid("empty sample"));
    }
    if n > l.trials || n > l.values / (if global { 2 * dim } else { dim }) {
        return Err(Error::Limit("joint trials"));
    }
    let decision = if global {
        None
    } else {
        let minimum = lift(&num(&j["minimum"])?)?;
        if minimum < BigInt::from(0) || minimum > grid() {
            return Err(Error::Invalid("joint threshold"));
        }
        Some((rule.accepts(&row(&j["measured"])?)?, minimum))
    };
    let mut hits = 0;
    let mut accepted_count = 0;
    let mut consumer = 0;
    let mut producer = 0;
    let mut observe = |x: &[Decimal], y: Option<&[Decimal]>| -> Result<()> {
        let c = rule.conforms(x)?;
        hits += usize::from(c);
        if let Some(y) = y {
            let a = rule.accepts(y)?;
            accepted_count += usize::from(a);
            consumer += usize::from(!c && a);
            producer += usize::from(c && !a);
        }
        Ok(())
    };
    if kind == "samples" {
        for x in array(&j[kind])? {
            observe(&row(x)?, None)?;
        }
    } else if kind == "pairs" {
        for pair in array(&j[kind])? {
            let [x, y] = array(pair)? else {
                return Err(Error::Invalid("joint pair"));
            };
            observe(&row(x)?, Some(&row(y)?))?;
        }
    } else {
        draw_normal(&j, kind, n, dim, observe)?;
    }
    let pc = probability(hits, n)?;
    if global {
        let p = |v| probability(v, n).map(|p| p.to_string());
        return Ok(json!({
            "pc": pc.to_string(), "pa": p(accepted_count)?,
            "consumer": p(consumer)?, "producer": p(producer)?
        })
        .to_string());
    }
    let (accepted, minimum) = decision.ok_or(Error::Invalid("missing joint decision"))?;
    // Compare the exact count before rounding the published probability.
    let meets = grid() * hits >= minimum * n;
    Ok(json!({
        "accepted": accepted, "hits": hits, "trials": n, "pc": pc.to_string(), "meets": meets,
        "consumer": accepted.then_some(probability(n-hits,n)?.to_string()),
        "producer": (!accepted).then_some(pc.to_string())
    })
    .to_string())
}

// One shared stream, including the additive error vector of each process trial.
fn draw_normal(
    j: &Value,
    kind: &str,
    n: usize,
    dim: usize,
    mut observe: impl FnMut(&[Decimal], Option<&[Decimal]>) -> Result<()>,
) -> Result<()> {
    let mut random = Sampler::new(
        text(&j["seed"])?
            .parse()
            .map_err(|_| Error::Invalid("seed"))?,
    );
    let means = row(&j["means"])?;
    if means.len() != dim {
        return Err(Error::Invalid("joint mean"));
    }
    let zeros = vec![Decimal::from_int(0)?; dim];
    if kind == "correlated" {
        let u = row(&j["u"])?;
        let r = matrix(&j["correlations"])?;
        if u.len() != dim {
            return Err(Error::Invalid("joint uncertainties"));
        }
        DccGum::from_correlations(&u, &r)?;
        let g = Gaussian::new(zeros, &r)?;
        for _ in 0..n {
            let mut x = g.draw(&mut random)?;
            for ((v, m), s) in x.iter_mut().zip(&means).zip(&u) {
                *v = m.checked_add(&multiply(v, s)?)?;
            }
            observe(&x, None)?;
        }
    } else {
        let g = Gaussian::new(means, &covariance(j, "covariance")?)?;
        let error = if kind == "process" {
            let bias = j.get("bias").map(row).transpose()?.unwrap_or(zeros);
            Some(Gaussian::new(bias, &covariance(j, "errors")?)?)
        } else {
            None
        };
        for _ in 0..n {
            let x = g.draw(&mut random)?;
            if let Some(e) = &error {
                let mut y = e.draw(&mut random)?;
                for (v, t) in y.iter_mut().zip(&x) {
                    *v = t.checked_add(v)?;
                }
                observe(&x, Some(&y))?;
            } else {
                observe(&x, None)?;
            }
        }
    }
    Ok(())
}
