//! Decimal-string JSON bindings shared with WebAssembly.
mod decisions;
mod joint;
mod models;
mod verification;
use crate::{
    decision::{Bounds, ConformityRule, GlobalRisk, SpecificRisk},
    dsi::{Quantity, Uncertainty},
    gum::DccGum,
    monte_carlo::*,
    parse_decimal as dec, Decimal, Error, Measurement, Result,
};
pub use decisions::{
    check_mcbor_statements, check_statements, decide, decide_joint, issue_statements,
};
pub use joint::assess_joint;
pub use models::{calibrate, propagate_gum};
use serde_json::{json, Value};
pub use verification::{assess_cose, assess_xml, inspect_document};
pub(crate) fn parse(input: &str) -> Result<Value> {
    if input.len() > 8 * 1024 * 1024 {
        return Err(Error::Limit("simulation JSON"));
    }
    serde_json::from_str(input).map_err(|_| Error::Invalid("simulation JSON"))
}
pub(crate) fn text(x: &Value) -> Result<&str> {
    x.as_str().ok_or(Error::Invalid("expected string"))
}
pub(crate) fn number(x: &str) -> Result<Decimal> {
    if x.len() > 4096 {
        return Err(Error::Limit("numeric token"));
    }
    dec(x)
}
pub(crate) fn array(x: &Value) -> Result<&[Value]> {
    x.as_array()
        .map(Vec::as_slice)
        .ok_or(Error::Invalid("sample array"))
}
pub(crate) fn row(xs: &Value) -> Result<Vec<Decimal>> {
    array(xs)?.iter().map(|x| number(text(x)?)).collect()
}
pub(crate) fn count(v: &Value) -> Result<usize> {
    v.as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .ok_or(Error::Invalid("simulation count"))
}

fn num(v: &Value) -> Result<Decimal> {
    number(text(v)?)
}
/// Decode inclusive simulation limits with the same ceilings as WebAssembly.
pub fn simulation_limits(settings: &str) -> Result<Limits> {
    limits(&parse(settings)?)
}

pub(crate) fn limits(v: &Value) -> Result<Limits> {
    let mut l = Limits::default();
    for field in ["maxTrials", "maxValues"] {
        if v[field].as_i64().is_some_and(|x| x < 0) {
            return Err(Error::Limit("negative simulation budget"));
        }
    }
    if let Some(t) = v.get("maxTrials") {
        l.trials = l.trials.min(count(t)?)
    }
    if let Some(t) = v.get("maxValues") {
        l.values = l.values.min(count(t)?)
    }
    Ok(l)
}
fn comparison(c: &Comparison) -> Value {
    json!({"gumLower":c.gum_lower.to_string(),"gumUpper":c.gum_upper.to_string(),"dl":c.lower_difference.to_string(),"dh":c.upper_difference.to_string(),"delta":c.delta.to_string(),"agree":c.agree})
}
/// Compare two XML quantities, supplied bounds, or an adaptive simulation.
/// Decimal inputs and outputs are strings. Only adaptive runs call the model.
pub fn validate_gum(settings: &str, model: impl FnMut() -> Result<Decimal>) -> Result<String> {
    let v = parse(settings)?;
    let digits = count(&v["digits"])?;
    if ["xml", "bounds", "maxBatches"]
        .iter()
        .filter(|&&key| v.get(key).is_some())
        .count()
        != 1
    {
        return Err(Error::Invalid("expected one comparison source"));
    }
    if let Some(xml) = v.get("xml") {
        let c = compare_intervals(
            &Quantity::parse(text(&v["gumXml"])?)?,
            &Quantity::parse(text(xml)?)?,
            digits,
        )?;
        return Ok(json!({"comparison":comparison(&c)}).to_string());
    }
    let estimate = num(&v["estimate"])?;
    let unit = text(&v["unit"])?;
    let k = num(&v["k"])?;
    let mut coverage = Coverage::new(num(&v["probability"])?)?;
    coverage.limits = limits(&v)?;
    let prediction = if let Some(matrix) = v.get("covariance") {
        let matrix = array(matrix)?.iter().map(row).collect::<Result<Vec<_>>>()?;
        DccGum::from_covariance(&matrix)?.propagate(&row(&v["sensitivities"])?, &k)?
    } else {
        DccGum::from_correlations(&[num(&v["inputU"])?], &[vec![Decimal::from_int(1)?]])?
            .propagate(&[num(&v["sensitivity"])?], &k)?
    };
    let gum = Quantity::real(
        &estimate.to_string(),
        unit,
        Some(Uncertainty::expanded(
            &prediction.expanded_uncertainty.to_string(),
            &k.to_string(),
            &coverage.probability.to_string(),
        )?),
    )?;
    let (mut output, reading) = if let Some(bounds) = v.get("bounds") {
        let [lo, hi] = array(bounds)? else {
            return Err(Error::Invalid("interval bounds"));
        };
        let mu = Uncertainty::coverage_interval(
            &num(&v["u"])?,
            &num(lo)?,
            &num(hi)?,
            &num(v.get("mcP").unwrap_or(&v["probability"]))?,
        )?;
        let mc = Quantity::real(
            &estimate.to_string(),
            text(v.get("mcUnit").unwrap_or(&v["unit"]))?,
            Some(mu),
        )?;
        let c = compare_intervals(&gum, &mc, digits)?;
        (json!({"comparison":comparison(&c)}), mc)
    } else {
        let interval = match text(&v["interval"])? {
            "symmetric" => Interval::Symmetric,
            "shortest" => Interval::Shortest,
            _ => return Err(Error::Invalid("interval")),
        };
        let report = prediction.validate_with_monte_carlo(
            &estimate,
            Adaptive {
                digits,
                max_batches: count(&v["maxBatches"])?,
            },
            &coverage,
            interval,
            model,
        )?;
        let sim = report.simulation;
        let mc = sim.result;
        let status = match report.status {
            ValidationStatus::Validated => "validated",
            ValidationStatus::NotValidated => "notValidated",
            ValidationStatus::Inconclusive => "inconclusive",
        };
        (
            json!({"comparison":comparison(&report.comparison),"status":status,"validated":report.status==ValidationStatus::Validated,
           "mc":{"mean":mc.estimate.to_string(),"u":mc.u.to_string(),"lower":mc.lower.to_string(),"upper":mc.upper.to_string(),
           "probability":mc.probability.to_string(),"interval":v["interval"],"trials":mc.trials,"batches":sim.batches,
           "converged":sim.converged,"tolerance":sim.tolerances[0].to_string()}}),
            mc.to_dsi(unit)?,
        )
    };
    if v["capture"] == true {
        output["gumXml"] = json!(gum.to_xml());
        output["xml"] = json!(reading.to_xml());
    }
    Ok(output.to_string())
}

fn bounds(v: &Value) -> Result<Bounds> {
    Bounds::new(
        v.get("lower").map(num).transpose()?.as_ref(),
        v.get("upper").map(num).transpose()?.as_ref(),
    )
}
fn item(r: SpecificRisk) -> Value {
    json!({"pc":r.conformity.to_string(),"outside":r.outside.to_string(),"accepted":r.accepted,
        "consumer":r.consumer.map(|x|x.to_string()),"producer":r.producer.map(|x|x.to_string())})
}
fn global(r: GlobalRisk) -> Value {
    json!({"pc":r.conformity.to_string(),"pa":r.acceptance.to_string(),"consumer":r.consumer.to_string(),"producer":r.producer.to_string()})
}
fn mpe(v: &Value) -> Result<SpecificRisk> {
    let live = Measurement::parse(text(&v["live"])?)?;
    let reference = Measurement::parse(text(&v["reference"])?)?;
    let u = live
        .uncertainty()
        .ok_or(Error::Invalid("missing uncertainty"))?;
    let k = num(&v["k"])?;
    if !k.compare_quantity(&u.effective_coverage_factor()).is_eq()
        || reference.uncertainty().is_some()
    {
        return Err(Error::Invalid(
            "normal MPE requires a known reference and the stated factor",
        ));
    }
    let rule = crate::calibration::Mpe {
        percent: num(&v["relativeMpePercent"])?,
        floor: dec("0")?,
        guarded: v["guarded"].as_bool().ok_or(Error::Invalid("MPE guard"))?,
    };
    let result = rule.check(&live, &reference, &k)?;
    ConformityRule::mpe_normal(
        &result.systematic,
        &result.limit,
        &result.uncertainty,
        &k,
        rule.guarded,
    )
}
fn sample_values(q: &Quantity, unit: &str) -> Result<Vec<Decimal>> {
    let Quantity::Measurement(m) = q else {
        return Err(Error::Invalid("sample list"));
    };
    if m.name() != "realListXMLList"
        || m.metadata
            .unit
            .as_ref()
            .is_none_or(|u| u.values().len() != 1 || u.values()[0].as_str() != unit)
    {
        return Err(Error::Invalid("sample list unit"));
    }
    m.values
        .first()
        .iter()
        .map(|x| x.decimal().cloned().ok_or(Error::Invalid("sample value")))
        .collect()
}
/// Assess a specific or global risk using decimal text and optional D-SI XML.
pub fn assess_conformity(settings: &str) -> Result<String> {
    let v = parse(settings)?;
    let kind = text(&v["kind"])?;
    if kind == "mpe" {
        return Ok(item(mpe(&v)?).to_string());
    }
    let tolerance = bounds(&v["tolerance"])?;
    let rule = match (v.get("guard"), v.get("acceptance")) {
        (Some(_), Some(_)) => return Err(Error::Invalid("ambiguous acceptance limits")),
        (Some(g), _) => ConformityRule::guarded(tolerance, &num(g)?)?,
        (_, a) => ConformityRule::new(tolerance, a.map(bounds).transpose()?)?,
    };
    let l = limits(&v)?;
    let unit = || text(v.get("limitUnit").unwrap_or(&v["unit"]));
    let n = |key: &str| num(&v[key]);
    let capture = v["capture"] == true;
    let mut xml = None;
    let mut output = match kind {
        "capability" => json!({"cm":rule.capability(&n("u")?)?.to_string()}),
        "global" => global(rule.global_normal(
            &n("mean")?,
            &n("process")?,
            &n("measurement")?,
            &v.get("bias").map(num).transpose()?.unwrap_or(dec("0")?),
        )?),
        "pairs" => {
            let pairs = array(&v["pairs"])?;
            if pairs.len() > l.trials.min(l.values / 2) {
                return Err(Error::Limit("pair count"));
            }
            let pairs = pairs
                .iter()
                .map(|pair| {
                    let [x, y] = array(pair)? else {
                        return Err(Error::Invalid("pair"));
                    };
                    Ok([num(x)?, num(y)?])
                })
                .collect::<Result<Vec<_>>>()?;
            global(rule.global_samples(&pairs, l)?)
        }
        "normal" => item(rule.normal(
            &n("measured")?,
            &n("u")?,
            v.get("estimate").map(num).transpose()?.as_ref(),
        )?),
        "uniform" => item(rule.uniform(&n("measured")?, &n("minimum")?, &n("maximum")?)?),
        "samples" => {
            let xs = if let Some(s) = v.get("xml") {
                sample_values(&Quantity::parse(text(s)?)?, unit()?)?
            } else {
                if array(&v["samples"])?.len() > l.trials.min(l.values) {
                    return Err(Error::Limit("sample count"));
                }
                row(&v["samples"])?
            };
            let r = rule.samples(&n("measured")?, &xs, l)?;
            if capture {
                xml = Some(Quantity::real_list(&xs, &[unit()?])?.to_xml())
            }
            item(r)
        }
        "standard" | "expanded" | "interval" => {
            let q = if let Some(s) = v.get("xml") {
                Quantity::parse(text(s)?)?
            } else {
                let mu = match kind {
                    "interval" => Uncertainty::coverage_interval(
                        &n("u")?,
                        &n("minimum")?,
                        &n("maximum")?,
                        &n("p")?,
                    )?,
                    _ => {
                        let u = n("u")?.to_string();
                        let mu = if kind == "standard" {
                            Uncertainty::standard(&u)?
                        } else {
                            Uncertainty::expanded(&u, &n("k")?.to_string(), "NaN")?
                        };
                        mu.with_distribution(
                            v.get("distribution")
                                .map(text)
                                .transpose()?
                                .unwrap_or("normal"),
                        )?
                    }
                };
                Quantity::real(&n("measured")?.to_string(), text(&v["unit"])?, Some(mu))?
            };
            if capture {
                xml = Some(q.to_xml())
            }
            if kind == "interval" {
                let r = rule.interval_reading(&q, unit()?)?;
                json!({"accepted":r.accepted,"low":r.minimum.to_string(),"high":r.maximum.to_string()})
            } else {
                item(rule.normal_reading(&q, unit()?)?)
            }
        }
        _ => return Err(Error::Invalid("assessment kind")),
    };
    if let Some(s) = xml {
        output["xml"] = json!(s)
    }
    Ok(output.to_string())
}
