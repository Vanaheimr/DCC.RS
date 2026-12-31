//! Apply the caller's rule independently of the convention declared in the document.
use super::{array, models::matrix, num, number, parse, row, text};
use crate::{
    decision::{matches_statement, Bounds, DecisionRule, Guard, JointRegion, JointRule, Mode},
    mcbor::McborDocument,
    model::{Certificate, DataEntry, StatementList, StatementMetaData},
    schematron, Decimal, Document, Error, Result,
};
use serde_json::{json, Value};

// Misspelling a guard or endpoint must not silently widen acceptance.
pub(super) fn fields(v: &Value, allowed: &[&str]) -> Result<()> {
    let obj = v.as_object().ok_or(Error::Invalid("decision object"))?;
    if obj.keys().any(|k| !allowed.contains(&k.as_str())) {
        return Err(Error::Invalid("unknown decision field"));
    }
    Ok(())
}
fn bounds(v: &Value) -> Result<Bounds> {
    fields(v, &["lower", "upper"])?;
    super::bounds(v)
}
fn region(v: &Value) -> Result<JointRegion> {
    if let Some(b) = v.get("box") {
        fields(v, &["box"])?;
        JointRegion::cartesian(array(b)?.iter().map(bounds).collect::<Result<_>>()?)
    } else {
        fields(v, &["center", "shape", "radius"])?;
        let radius = v
            .get("radius")
            .map(num)
            .transpose()?
            .unwrap_or(Decimal::from_int(1)?);
        JointRegion::ellipsoid(&row(&v["center"])?, &matrix(&v["shape"])?, &radius)
    }
}

pub(super) fn joint(j: &Value) -> Result<JointRule> {
    let units = array(&j["units"])?
        .iter()
        .map(text)
        .collect::<Result<Vec<_>>>()?;
    JointRule::new(
        &units,
        region(&j["tolerance"])?,
        j.get("acceptance").map(region).transpose()?,
    )
}

fn scalar(v: &Value) -> Result<DecisionRule> {
    fields(
        v,
        &[
            "mode",
            "unit",
            "tolerance",
            "acceptance",
            "guard",
            "multiplier",
        ],
    )?;
    let mode = match text(&v["mode"])? {
        "binary" => Mode::Binary,
        "nonBinary" => Mode::NonBinary,
        "passOnly" => Mode::PassOnly,
        "failOnly" => Mode::FailOnly,
        _ => return Err(Error::Invalid("decision mode")),
    };
    let guard = match (v.get("guard"), v.get("acceptance"), v.get("multiplier")) {
        (None, None, None) => Guard::Simple,
        (Some(w), None, None) => Guard::Fixed(num(w)?),
        (None, Some(a), None) => Guard::Acceptance(bounds(a)?),
        (None, None, Some(r)) => Guard::Expanded(num(r)?),
        _ => return Err(Error::Invalid("multiple guards")),
    };
    DecisionRule::new(mode, text(&v["unit"])?, bounds(&v["tolerance"])?, guard)
}

/// Apply a scalar rule to one reading and return its DCC status.
pub fn decide(rule: &str, value: &str, unit: &str, expanded: Option<&str>) -> Result<&'static str> {
    Ok(scalar(&parse(rule)?)?
        .decide(
            &number(value)?,
            unit,
            expanded.map(number).transpose()?.as_ref(),
        )?
        .as_str())
}

/// Report tolerance membership separately from acceptance for a JSON point.
pub fn decide_joint(rule: &str, point: &str) -> Result<String> {
    let config = parse(rule)?;
    let rule = document_rule(&config)?;
    let x = row(&parse(point)?)?;
    Ok(
        json!({"conforms":rule.conforms(&x)?, "accepted":rule.accepts(&x)?,
        "convention":rule.convention()})
        .to_string(),
    )
}

fn document_rule(j: &Value) -> Result<JointRule> {
    fields(
        j,
        &["kind", "units", "tolerance", "acceptance", "individual"],
    )?;
    if j.get("kind").is_some_and(|kind| kind != "dcc") {
        return Err(Error::Invalid("joint statement kind"));
    }
    joint(j)
}

fn expected(body: &Certificate, rule: &str) -> Result<Vec<StatementMetaData>> {
    let v = parse(rule)?;
    let qs = body
        .measurement_results
        .measurement_result
        .iter()
        .flat_map(|m| &m.results.result)
        .flat_map(|r| &r.data.entries)
        .map(|item| match item {
            DataEntry::Quantity(q) => Ok(q.as_ref()),
            _ => Err(Error::Invalid("expected a DCC quantity")),
        })
        .collect::<Result<Vec<_>>>()?;
    let Some(j) = v.get("joint") else {
        return Ok(vec![scalar(&v)?.statement(&qs)?]);
    };
    fields(&v, &["joint"])?;
    let mut statements = vec![document_rule(j)?.statement(&qs)?];
    let axes = array(&j["individual"])?;
    if axes.len() != qs.len() {
        return Err(Error::Invalid("individual rule count"));
    }
    for ((a, u), q) in axes.iter().zip(array(&j["units"])?).zip(qs) {
        statements.push(
            DecisionRule::new(Mode::Binary, text(u)?, bounds(a)?, Guard::Simple)?
                .statement(&[q])?,
        );
    }
    Ok(statements)
}

/// Issue statements in an unsigned draft. Existing statements are never overwritten.
pub fn issue_statements(xml: &str, rule: &str) -> Result<String> {
    let mut body = Document::parse(xml)?.into_unsigned()?;
    if body.administrative_data.statements.is_some() {
        return Err(Error::Invalid("existing statements"));
    }
    let statement = expected(&body, rule)?;
    body.administrative_data.statements = Some(Box::new(StatementList { statement }));
    body.to_canonical_xml()
}

fn errors(xml: &str) -> Result<Vec<&'static str>> {
    Ok(schematron::validate(xml)?
        .findings
        .into_iter()
        .filter(|f| f.role == schematron::Role::Error)
        .map(|f| f.id)
        .collect())
}

/// Check the declared statuses, rule descriptions and ordered references.
/// XSD and Schematron results do not authenticate the document.
pub fn check_statements(xml: &str, rule: &str) -> Result<String> {
    let doc = match Document::parse(xml) {
        Err(Error::Schema(_)) => {
            return Ok(json!({"rejected":true,"errors":errors(xml)?}).to_string())
        }
        other => other?,
    };
    let expected = expected(doc.body(), rule)?;
    let rows = doc
        .body()
        .administrative_data
        .statements
        .as_ref()
        .ok_or(Error::Invalid("missing statements"))?
        .statement
        .as_slice();
    let s = rows.first().ok_or(Error::Invalid("empty statements"))?;
    let statuses = if let Some(list) = &s.conformity_xml_list {
        list.split_ascii_whitespace().collect::<Vec<_>>()
    } else {
        vec![s
            .conformity
            .as_deref()
            .ok_or(Error::Invalid("missing status"))?]
    };
    let consistent = rows.len() == expected.len()
        && expected
            .iter()
            .zip(rows)
            .all(|(e, a)| matches_statement(e, a));
    let mut result = json!({"statuses":statuses,"convention":s.convention,"consistent":consistent,
        "valid":true,"errors":errors(xml)?});
    if expected.len() > 1 {
        result["individual"] = json!(rows[1..].iter().map(|r| &r.conformity).collect::<Vec<_>>());
    }
    Ok(result.to_string())
}

/// Check statements on an mCBOR-DCC document using the same external rule.
pub fn check_mcbor_statements(bytes: &[u8], rule: &str) -> Result<String> {
    check_statements(&McborDocument::from_mcbor(bytes)?.to_canonical_xml()?, rule)
}
