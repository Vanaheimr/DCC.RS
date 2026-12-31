//! JSON bindings for GUM propagation, budgets, calibration and MPE.
use super::*;
use crate::{
    calibration::{CalibrationCurve, Mpe, MpeResult},
    dsi::Matrix,
    gum::{Budget, Degrees, MAX_DIMENSION},
};
use std::fmt::Write;

pub(super) fn matrix(x: &Value) -> Result<Vec<Vec<Decimal>>> {
    let rows = array(x)?;
    if rows.len() > MAX_DIMENSION
        || rows
            .iter()
            .any(|r| r.as_array().is_some_and(|a| a.len() > MAX_DIMENSION))
    {
        return Err(Error::Limit("matrix dimension"));
    }
    rows.iter().map(row).collect()
}
fn degrees(d: &Degrees) -> String {
    match d {
        Degrees::Infinite => "INF".into(),
        Degrees::Finite(x) => x.to_string(),
    }
}
fn budget(b: Budget) -> Value {
    let r = b.result;
    let coverage=b.coverage.map(|c|json!({
        "probability":c.probability.to_string(),"degrees":c.degrees.iter().map(degrees).collect::<Vec<_>>(),
        "effective":degrees(&c.effective),"table":degrees(&c.table)
    }));
    let inputs=b.inputs.iter().map(|x|json!({
        "sensitivity":x.sensitivity.to_string(),"standard":x.standard.to_string(),
        "signed":x.signed.to_string(),"diagonal":x.diagonal.to_string(),
        "allocated":x.allocated.to_string(),"fraction":x.fraction.as_ref().map(ToString::to_string)
    })).collect::<Vec<_>>();
    let pairs = b
        .pairs
        .iter()
        .map(|x| {
            json!({
                "first":x.first,"second":x.second,"covariance":x.covariance.to_string(),
                "correlation":x.correlation.to_string(),"cross":x.cross.to_string()
            })
        })
        .collect::<Vec<_>>();
    json!({"budget":{"variance":r.variance.to_string(),"standard":r.standard_uncertainty.to_string(),
        "expanded":r.expanded_uncertainty.to_string(),"k":r.coverage_factor.to_string(),
        "coverage":coverage,"inputs":inputs,"pairs":pairs}})
}
fn compact(v: &Value) -> Result<bool> {
    match text(v)? {
        "compact" => Ok(true),
        "structured" => Ok(false),
        _ => Err(Error::Invalid("table format")),
    }
}
/// Propagate a Jacobian or compute a single-output uncertainty budget. With
/// a covariance input, request compact or structured D-SI XML using format.
pub fn propagate_gum(settings: &str) -> Result<String> {
    let v = parse(settings)?;
    let mut xml = None;
    let format = v.get("format").map(compact).transpose()?;
    if ["xml", "covariance", "correlations"]
        .iter()
        .filter(|&&key| v.get(key).is_some())
        .count()
        != 1
    {
        return Err(Error::Invalid("expected one GUM model"));
    }
    let model = if let Some(source) = v.get("xml") {
        let m = Matrix::parse(text(source)?)?;
        if format.is_some_and(|c| m.is_compact() != c) {
            return Err(Error::Invalid("matrix format"));
        }
        m.gum()?
    } else if let Some(covariance) = v.get("covariance") {
        let cov = matrix(covariance)?;
        let units: Vec<Vec<String>> = if let Some(u) = v.get("units") {
            serde_json::from_value(u.clone()).map_err(|_| Error::Invalid("covariance units"))?
        } else {
            vec![vec![r"\one".into(); cov.len()]; cov.len()]
        };
        let model = DccGum::from_covariance_with_units(&cov, &units)?;
        if let Some(c) = format {
            xml = Some(Matrix::new(&cov, &units, c)?.to_xml())
        }
        model
    } else {
        DccGum::from_correlations(&row(&v["uncertainties"])?, &matrix(&v["correlations"])?)?
    };
    let jacobian = matrix(&v["jacobian"])?;
    let k = v.get("k").map(num).transpose()?.unwrap_or(dec("2")?);
    let mut out = if let Some(b) = v.get("budget") {
        let [c] = jacobian.as_slice() else {
            return Err(Error::Invalid("one budget output required"));
        };
        if !b.is_object() {
            return Err(Error::Invalid("budget settings"));
        }
        let result = if let Some(df) = b.get("degrees") {
            let df = array(df)?
                .iter()
                .map(|x| {
                    Ok(if x == "INF" {
                        Degrees::Infinite
                    } else {
                        Degrees::Finite(num(x)?)
                    })
                })
                .collect::<Result<Vec<_>>>()?;
            model.budget_for_probability(
                c,
                &df,
                &b.get("probability")
                    .map(num)
                    .transpose()?
                    .unwrap_or(dec(".95")?),
            )?
        } else {
            if b.get("probability").is_some() {
                return Err(Error::Invalid("missing degrees"));
            }
            model.budget(c, &k)?
        };
        budget(result)
    } else {
        let joint = model.propagate_many(&jacobian, &k)?;
        let mut outputs = Vec::new();
        for (c, y) in jacobian.iter().zip(&joint.outputs) {
            let single = model.propagate(c, &k)?;
            outputs.push(json!({"variance":single.variance.to_string(),"standard":single.standard_uncertainty.to_string(),
                "expanded":single.expanded_uncertainty.to_string(),"k":single.coverage_factor.to_string(),
                "jointStandard":y.standard_uncertainty.to_string(),"jointExpanded":y.expanded_uncertainty.to_string()}))
        }
        let covariance = joint
            .covariance
            .iter()
            .map(|r| r.iter().map(ToString::to_string).collect::<Vec<_>>())
            .collect::<Vec<_>>();
        json!({"outputs":outputs,"covariance":covariance})
    };
    if let Some(x) = xml {
        out["xml"] = json!(x)
    }
    Ok(out.to_string())
}

fn encode(x: &Measurement) -> Result<String> {
    let mut out = String::new();
    for byte in x.to_cbor()? {
        write!(out, "{byte:02x}").unwrap()
    }
    Ok(out)
}
fn decode(v: &Value) -> Result<Measurement> {
    let s = text(v)?;
    if !s.is_ascii() || s.len() % 2 != 0 {
        return Err(Error::Invalid("hex"));
    }
    let bytes = (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).map_err(|_| Error::Invalid("hex")))
        .collect::<Result<Vec<_>>>()?;
    Ok(Measurement::from_cbor(&bytes)?)
}
fn measurement(v: &Value) -> Result<Measurement> {
    let s = text(v)?;
    if s.len() > 4096 {
        return Err(Error::Limit("reading"));
    }
    Ok(Measurement::parse(s)?)
}
fn summary(m: &Measurement) -> Value {
    let u = m.uncertainty();
    json!({"value":m.value().to_string(),"prefix":m.prefix().exponent(),
        "uncertainty":u.map(|x|x.magnitude().to_string()),"k":u.and_then(|x|x.coverage_factor()).map(ToString::to_string)})
}
fn decision(r: MpeResult) -> Value {
    json!({"compliant":r.compliant,"systematic":r.systematic.to_string(),"limit":r.limit.to_string(),
        "guard":r.guard.to_string(),"uncertainty":r.uncertainty.to_string()})
}
/// Evaluate text readings or a D-SI/mCBOR transfer. Supply standard instead
/// of a table to check the maximum permissible error of a single measurement.
pub fn calibrate(settings: &str) -> Result<String> {
    let v = parse(settings)?;
    let boolean = |key: &str| {
        v.get(key)
            .map(|x| x.as_bool().ok_or(Error::Invalid("expected boolean")))
            .transpose()
            .map(|b| b.unwrap_or(false))
    };
    let k = v.get("factor").map(num).transpose()?.unwrap_or(dec("2")?);
    let rule = || -> Result<Mpe> {
        Ok(Mpe {
            percent: num(&v["percent"])?,
            floor: v.get("floor").map(num).transpose()?.unwrap_or(dec("0")?),
            guarded: boolean("guarded")?,
        })
    };
    let wire = v.get("transfer");
    if wire.is_some()
        && ["reference", "indicated", "live", "standard"]
            .iter()
            .any(|&key| v.get(key).is_some())
    {
        return Err(Error::Invalid("ambiguous calibration transfer"));
    }
    let live = if let Some(w) = wire {
        decode(&w["liveHex"])?
    } else {
        measurement(&v["live"])?
    };
    if let Some(r) = v.get("standard") {
        return Ok(json!({"mpe":decision(rule()?.check(&live,&measurement(r)?,&k)?)}).to_string());
    }
    let mut received = None;
    let mut transfer = None;
    let curve = if let Some(w) = wire {
        let corrected = decode(&w["correctedHex"])?;
        if !live.unit().same_unit_quantity(corrected.unit()) {
            return Err(Error::Invalid("calibration unit"));
        }
        received = Some(summary(&corrected));
        CalibrationCurve::from_dsi(
            &Quantity::parse(text(&w["referenceXml"])?)?,
            &Quantity::parse(text(&w["indicatedXml"])?)?,
        )?
    } else {
        let readings = |name: &str| {
            array(&v[name])?
                .iter()
                .map(measurement)
                .collect::<Result<Vec<_>>>()
        };
        let r = readings("reference")?;
        let i = readings("indicated")?;
        let curve = CalibrationCurve::new(&r, &i)?;
        if let Some(fmt) = v.get("format") {
            let compact = compact(fmt)?;
            transfer = Some(
                json!({"referenceXml":Quantity::from_measurements(&r,compact)?.to_xml(),
                "indicatedXml":Quantity::from_measurements(&i,compact)?.to_xml(),"liveHex":encode(&live)?}),
            )
        }
        curve
    };
    let extrapolate = boolean("extrapolate")?;
    let result = if let Some(c) = v.get("correlations") {
        curve.evaluate_correlated(&live, &matrix(c)?, &k, extrapolate)?
    } else {
        curve.evaluate(&live, extrapolate)?
    };
    if let Some(w) = &mut transfer {
        w["correctedHex"] = json!(encode(&result.corrected)?)
    }
    let mpe = if v.get("percent").is_some() {
        Some(decision(rule()?.check_evaluation(&result)?))
    } else {
        None
    };
    Ok(json!({"corrected":summary(&result.corrected),"correction":result.correction.to_string(),
        "systematic":result.systematic.to_string(),"calibration":result.calibration.to_string(),
        "uncertainty":result.combined.to_string(),"k":result.k.to_string(),"extrapolated":result.extrapolated,
        "mpe":mpe,"transfer":transfer,"received":received}).to_string())
}
