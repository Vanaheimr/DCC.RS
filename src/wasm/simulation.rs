//! Decimal text at the JavaScript boundary, including the callback results.
use super::error;
use crate::{dsi::Quantity, monte_carlo::*, parse_decimal as dec, Decimal, Error, Result};
use serde_json::{json, Value};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(typescript_type = "() => string")]
    pub type Model;
    #[wasm_bindgen(method,catch,js_name=call)]
    fn invoke(this: &Model, context: &JsValue) -> std::result::Result<JsValue, JsValue>;
}
fn draw(model: &Model) -> Result<String> {
    model
        .invoke(&JsValue::UNDEFINED)
        .map_err(|_| Error::Invalid("model callback"))?
        .as_string()
        .ok_or(Error::Invalid("decimal model output"))
}
fn parse(input: &str) -> Result<Value> {
    if input.len() > 8 * 1024 * 1024 {
        return Err(Error::Limit("simulation JSON"));
    }
    serde_json::from_str(input).map_err(|_| Error::Invalid("simulation JSON"))
}
fn text(x: &Value) -> Result<&str> {
    x.as_str().ok_or(Error::Invalid("expected string"))
}
fn number(x: &str) -> Result<Decimal> {
    if x.len() > 4096 {
        return Err(Error::Limit("numeric token"));
    }
    dec(x)
}
fn array(x: &Value) -> Result<&[Value]> {
    x.as_array()
        .map(Vec::as_slice)
        .ok_or(Error::Invalid("sample array"))
}
fn row(xs: &Value) -> Result<Vec<Decimal>> {
    array(xs)?.iter().map(|x| number(text(x)?)).collect()
}
fn count(v: &Value) -> Result<usize> {
    v.as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .ok_or(Error::Invalid("simulation count"))
}
fn options(v: &Value) -> Result<(Coverage, Option<Adaptive>)> {
    if !v.is_object() {
        return Err(Error::Invalid("simulation options"));
    }
    let sources = ["trials", "maxBatches", "samples", "sampleXml"];
    if sources.iter().filter(|&&key| v.get(key).is_some()).count() != 1 {
        return Err(Error::Invalid("expected one simulation input"));
    }
    let mut c = Coverage::new(number(
        v.get("probability")
            .map(text)
            .transpose()?
            .unwrap_or("0.95"),
    )?)?;
    if let Some(t) = v.get("maxTrials") {
        c.limits.trials = c.limits.trials.min(count(t)?)
    }
    if let Some(t) = v.get("maxValues") {
        c.limits.values = c.limits.values.min(count(t)?)
    }
    let adaptive = match v.get("maxBatches") {
        Some(b) => Some(Adaptive {
            max_batches: count(b)?,
            digits: v.get("digits").map(count).transpose()?.unwrap_or(2),
        }),
        None => None,
    };
    Ok((c, adaptive))
}
fn strings(xs: &[Decimal]) -> Vec<String> {
    xs.iter().map(ToString::to_string).collect()
}

#[wasm_bindgen(js_name=MonteCarloSampler)]
pub struct BrowserSampler(Sampler);
#[wasm_bindgen(js_class=MonteCarloSampler)]
impl BrowserSampler {
    #[wasm_bindgen(constructor)]
    pub fn new(seed: u64) -> Self {
        Self(Sampler::new(seed))
    }
    pub fn uniform(&mut self) -> std::result::Result<String, JsError> {
        Ok(self.0.uniform().map_err(error)?.to_string())
    }
    pub fn normal(&mut self, mean: &str, u: &str) -> std::result::Result<String, JsError> {
        Ok(self
            .0
            .normal(&number(mean).map_err(error)?, &number(u).map_err(error)?)
            .map_err(error)?
            .to_string())
    }
    pub fn rectangular(&mut self, low: &str, high: &str) -> std::result::Result<String, JsError> {
        Ok(self
            .0
            .rectangular(&number(low).map_err(error)?, &number(high).map_err(error)?)
            .map_err(error)?
            .to_string())
    }
    pub fn triangular(&mut self, low: &str, high: &str) -> std::result::Result<String, JsError> {
        Ok(self
            .0
            .triangular(&number(low).map_err(error)?, &number(high).map_err(error)?)
            .map_err(error)?
            .to_string())
    }
}
#[wasm_bindgen(js_name=MonteCarloGaussian)]
pub struct BrowserGaussian(Gaussian);
#[wasm_bindgen(js_class=MonteCarloGaussian)]
impl BrowserGaussian {
    #[wasm_bindgen(constructor)]
    pub fn new(means: &str, covariance: &str) -> std::result::Result<Self, JsError> {
        let build = || -> Result<Self> {
            let v = parse(covariance)?;
            let matrix = array(&v)?.iter().map(row).collect::<Result<Vec<_>>>()?;
            Gaussian::new(row(&parse(means)?)?, &matrix).map(Self)
        };
        build().map_err(error)
    }
    pub fn draw(&self, random: &mut BrowserSampler) -> std::result::Result<String, JsError> {
        Ok(json!(strings(&self.0.draw(&mut random.0).map_err(error)?)).to_string())
    }
}

fn scalar(v: &Value, model: &Model) -> Result<Value> {
    let (c, adaptive_options) = options(v)?;
    let name = v
        .get("interval")
        .map(text)
        .transpose()?
        .unwrap_or("symmetric");
    let interval = match name {
        "symmetric" => Interval::Symmetric,
        "shortest" => Interval::Shortest,
        _ => return Err(Error::Invalid("interval")),
    };
    let mut out = json!({});
    let mut captured = Vec::new();
    let unit = v.get("unit").map(text).transpose()?;
    let capture = match v.get("capture") {
        None | Some(Value::Bool(false)) => false,
        Some(Value::Bool(true))
            if unit.is_some() && v.get("samples").is_none() && v.get("sampleXml").is_none() =>
        {
            true
        }
        _ => return Err(Error::Invalid("capture requires a model and unit")),
    };
    let next = || {
        let x = number(&draw(model)?)?;
        if capture {
            captured.push(x.clone())
        }
        Ok(x)
    };
    let t = if let Some(xml) = v.get("sampleXml") {
        let Quantity::Measurement(m) = Quantity::parse(text(xml)?)? else {
            return Err(Error::Invalid("sample list"));
        };
        if m.name() != "realListXMLList"
            || m.metadata
                .unit
                .as_ref()
                .is_none_or(|u| u.values().len() != 1 || Some(u.values()[0].as_str()) != unit)
        {
            return Err(Error::Invalid("sample list unit"));
        }
        let values = m
            .values
            .first()
            .iter()
            .map(|x| x.decimal().cloned().ok_or(Error::Invalid("finite sample")))
            .collect::<Result<Vec<_>>>()?;
        summarize(&values, &c, interval)?
    } else if let Some(samples) = v.get("samples") {
        summarize(&row(samples)?, &c, interval)?
    } else if let Some(settings) = adaptive_options {
        let a = adaptive(settings, &c, interval, next)?;
        out = json!({"batches":a.batches,"converged":a.converged,"tolerance":a.tolerances[0].to_string()});
        a.result
    } else {
        propagate(count(&v["trials"])?, &c, interval, next)?
    };
    if let Some(unit) = unit {
        out["resultXml"] = json!(t.to_dsi(unit)?.to_xml());
        if capture {
            out["xml"] = json!(Quantity::real_list(&captured, &[unit])?.to_xml())
        }
    }
    out["mean"] = json!(t.estimate.to_string());
    out["u"] = json!(t.u.to_string());
    out["lower"] = json!(t.lower.to_string());
    out["upper"] = json!(t.upper.to_string());
    out["interval"] = json!(name);
    out["trials"] = json!(t.trials);
    out["probability"] = json!(t.probability.to_string());
    Ok(out)
}

fn joint(v: &Value, model: &Model) -> Result<Value> {
    let (c, adaptive_options) = options(v)?;
    if v.get("sampleXml").is_some() || (v.get("bins").is_some() && v.get("samples").is_none()) {
        return Err(Error::Invalid("joint simulation input"));
    }
    let name = v
        .get("region")
        .map(text)
        .transpose()?
        .unwrap_or("ellipsoidal");
    let region = match name {
        "ellipsoidal" => Region::Ellipsoidal,
        "rectangular" => Region::Rectangular,
        _ => return Err(Error::Invalid("region")),
    };
    let next = || row(&parse(&draw(model)?)?);
    let mut out = json!({});
    let t = if let Some(samples) = v.get("samples") {
        let rows = array(samples)?
            .iter()
            .map(row)
            .collect::<Result<Vec<_>>>()?;
        if let Some(bins) = v.get("bins") {
            let g = smallest_region(&rows, count(bins)?, &c)?;
            return Ok(
                json!({"minimum":strings(&g.minimum),"maximum":strings(&g.maximum),"covered":g.covered,
                "cells":g.cells.iter().map(|v|json!({"indices":v.indices,"count":v.count})).collect::<Vec<_>>()}),
            );
        }
        summarize_many(&rows, &c, region)?
    } else if let Some(settings) = adaptive_options {
        let a = adaptive_many(settings, &c, region, next)?;
        let d = a.result.u.len();
        out = json!({"converged":a.converged,"batches":a.batches,"tolerances":strings(&a.tolerances[..d]),
            "rho":a.tolerances[d].to_string(),"kappa":a.tolerances[d+1].to_string()});
        a.result
    } else {
        propagate_many(count(&v["trials"])?, &c, region, next)?
    };
    if let Some(units) = v.get("units") {
        let axes = array(units)?.iter().map(text).collect::<Result<Vec<_>>>()?;
        out["compactXml"] = json!(t.to_dsi(&axes, true)?.to_xml());
        out["structuredXml"] = json!(t.to_dsi(&axes, false)?.to_xml());
    }
    out["trials"] = json!(t.trials);
    out["probability"] = json!(t.probability.to_string());
    out["region"] = json!(name);
    out["estimates"] = json!(strings(&t.estimates));
    out["u"] = json!(strings(&t.u));
    out["covariance"] = json!(t.covariance.iter().map(|r| strings(r)).collect::<Vec<_>>());
    out["correlation"] = json!(t
        .correlation
        .iter()
        .map(|r| r
            .iter()
            .map(|x| x.as_ref().map(ToString::to_string))
            .collect::<Vec<_>>())
        .collect::<Vec<_>>());
    out["k"] = json!(t.k.to_string());
    out["rank"] = json!(t.rank);
    out["covered"] = json!(t.covered);
    Ok(out)
}

#[wasm_bindgen(js_name=monteCarlo)]
pub fn monte_carlo(settings: &str, model: &Model) -> std::result::Result<String, JsError> {
    Ok(scalar(&parse(settings).map_err(error)?, model)
        .map_err(error)?
        .to_string())
}
#[wasm_bindgen(js_name=monteCarloMany)]
pub fn monte_carlo_many(settings: &str, model: &Model) -> std::result::Result<String, JsError> {
    Ok(joint(&parse(settings).map_err(error)?, model)
        .map_err(error)?
        .to_string())
}
#[wasm_bindgen(js_name=roundTripQuantity)]
pub fn quantity(xml: &str) -> std::result::Result<String, JsError> {
    Ok(Quantity::parse(xml).map_err(error)?.to_xml())
}
