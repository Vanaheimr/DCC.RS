//! JSON settings for bounded document inspection and signature assessment.
use super::{array, count, parse, text};
use crate::{
    mcbor::McborDocument,
    schematron::Role,
    signatures::{
        assessment::{self, Integrity, Validation, Verdict},
        cose, Options, Policy, Trust, VerificationKey,
    },
    Document, Error, Result,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};

fn options(v: &Value) -> Result<Options<'static>> {
    if !v.is_object() {
        return Err(Error::Invalid("document settings"));
    }
    let mut o = Options::default();
    let xml = &mut o.limits.xml;
    let c = &mut o.limits.cbor;
    for (field, limit) in [
        ("maxInputLength", &mut xml.input_length),
        ("maxXmlDepth", &mut xml.depth),
        ("maxElements", &mut xml.elements),
        ("maxAttributesPerElement", &mut xml.attributes),
        ("maxInputBytes", c.max_input_bytes.as_mut().unwrap()),
        ("maxCborDepth", &mut c.max_depth),
        ("maxItems", &mut c.max_items),
        ("maxStringBytes", &mut c.max_string_bytes),
        ("maxArrayItems", &mut c.max_array_items),
        ("maxMapPairs", &mut c.max_map_pairs),
        ("maxSignatures", &mut o.limits.signatures),
        ("maxKeyAttempts", &mut o.max_attempts),
    ] {
        if let Some(n) = v.get(field) {
            *limit = (*limit).min(count(n)?);
        }
    }
    o.limits.embedded_xml = *xml;
    Ok(o)
}

fn binary_limits(mut o: Options<'_>) -> Options<'_> {
    // Input XML budgets apply to each transported fragment. The full XML
    // generated internally remains bounded by the library's DOM defaults.
    o.limits.xml = Default::default();
    o
}

/// Parse a DCC input under explicit budgets. Auto inspection of a COSE
/// envelope never verifies or authenticates the document.
pub fn inspect_document(data: &[u8], format: &str, settings: &str) -> Result<()> {
    let o = options(&parse(settings)?)?;
    let b = binary_limits(o).limits;
    match format {
        "xml" => Document::parse_with_limits(
            std::str::from_utf8(data).map_err(|_| Error::Invalid("UTF-8 XML"))?,
            o.limits.xml,
        )
        .map(drop),
        "mcbor" => McborDocument::from_mcbor_with_options(data, b).map(drop),
        "auto" if data.starts_with(&[0xd8, 98]) => cose::inspect_unverified(data, b).map(drop),
        "auto" => McborDocument::parse_auto_with_options(
            data,
            if data.starts_with(&[0xd9, 0xd9, 0xf7]) {
                b
            } else {
                o.limits
            },
        )
        .map(drop),
        _ => Err(Error::Invalid("document format")),
    }
}

fn status(result: Option<bool>) -> &'static str {
    match result {
        Some(true) => "valid",
        Some(false) => "invalid",
        None => "notChecked",
    }
}
fn integrity(v: Integrity) -> &'static str {
    match v {
        Integrity::Valid => "valid",
        Integrity::Invalid => "invalid",
        Integrity::Unsigned => "unsigned",
        Integrity::NotChecked => "notChecked",
    }
}
fn encode(v: Verdict) -> String {
    let ids = |role| {
        let mut ids: Vec<_> = v
            .profile
            .iter()
            .flat_map(|p| &p.findings)
            .filter(|f| f.role == role)
            .map(|f| f.id)
            .collect();
        ids.sort_unstable();
        ids
    };
    let trust = if v.authenticated {
        "trusted"
    } else if v.integrity == Integrity::Valid {
        "untrusted"
    } else {
        "notEstablished"
    };
    let signers: Vec<_> = v
        .signers
        .iter()
        .map(|s| json!({"key":s.key_index,"integrity":integrity(s.integrity())}))
        .collect();
    json!({"integrity":integrity(v.integrity),"keyTrust":trust,"authenticated":v.authenticated,
        "policyStatus":status(v.policy),"schema":status(v.schema),"schematron":status(v.profile.as_ref().map(|p|p.is_valid())),
        "domainValidity":status(v.domain_validity()),"allValid":v.all_valid(),"accepted":v.accepted(),
        "rules":ids(Role::Error),"warnings":ids(Role::Warning),"signers":signers}).to_string()
}

fn run(
    settings: &str,
    verify: impl FnOnce(Options<'_>, Validation) -> Result<Verdict>,
) -> Result<String> {
    let v = parse(settings)?;
    let mut o = options(&v)?;
    o.policy = match v.get("policy").map(text).transpose()? {
        Some("RequireAllPresentValid") | None => Policy::All,
        Some("RequireHybrid") => Policy::Hybrid,
        Some("RequirePostQuantum") => Policy::PostQuantum,
        _ => return Err(Error::Invalid("signature policy")),
    };
    let mut keys = vec![];
    if let Some(entries) = v.get("keys") {
        for entry in array(entries)? {
            let spki = STANDARD
                .decode(text(&entry["spki"])?)
                .map_err(|_| Error::Invalid("base64 SPKI"))?;
            keys.push(VerificationKey::from_spki(
                text(&entry["algorithm"])?.parse()?,
                &spki,
            )?);
        }
        o.trust = Trust::Pinned(&keys);
    } else if v["embedded"] == true {
        o.trust = Trust::Embedded;
    }
    let flag = |name: &str| {
        v.get(name).map_or(Ok(true), |b| {
            b.as_bool().ok_or(Error::Invalid("validation flag"))
        })
    };
    let validation = Validation {
        schema: flag("schema")?,
        schematron: flag("schematron")?,
    };
    verify(o, validation).map(encode)
}

/// Assess original XML bytes with caller-provided key pins and validation flags.
pub fn assess_xml(source: &str, settings: &str) -> Result<String> {
    run(settings, |o, v| assessment::assess_xml(source, o, v))
}
/// Assess original attached COSE bytes with external authenticated data.
pub fn assess_cose(bytes: &[u8], aad: &[u8], settings: &str) -> Result<String> {
    run(settings, |o, v| {
        assessment::assess_cose(bytes, aad, binary_limits(o), v)
    })
}
