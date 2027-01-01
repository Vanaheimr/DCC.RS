//! Browser bindings for the pinned DCC profile.
mod simulation;

/// Two-sided coverage factor for decimal degrees or the Gaussian limit "INF".
#[wasm_bindgen(js_name=studentFactor)]
pub fn student_factor(probability: &str, degrees: &str) -> Result<String, JsError> {
    use crate::{assessment::number, gum::Degrees};
    let df = if degrees == "INF" {
        Degrees::Infinite
    } else {
        Degrees::Finite(number(degrees).map_err(error)?)
    };
    crate::gum::student_factor(&number(probability).map_err(error)?, &df)
        .map(|k| k.to_string())
        .map_err(error)
}

/// Propagate GUM models and compute signed budgets with decimal JSON.
#[wasm_bindgen(js_name=propagateGum)]
pub fn propagate_gum(settings: &str) -> Result<String, JsError> {
    crate::assessment::propagate_gum(settings).map_err(error)
}
/// Evaluate calibration tables and check permissible errors.
#[wasm_bindgen(js_name=calibrate)]
pub fn calibrate(settings: &str) -> Result<String, JsError> {
    crate::assessment::calibrate(settings).map_err(error)
}

use crate::{
    mcbor::McborDocument,
    schema, schematron,
    signatures::{cose, xml, Algorithm, Options, Report, SigningKey, Trust, VerificationKey},
    Document,
};
use serde_json::json;
use wasm_bindgen::prelude::*;

fn error(e: crate::Error) -> JsError {
    match e.limit_code() {
        Some(code) => JsError::new(&format!("{code}: {e}")),
        None => JsError::new(&e.to_string()),
    }
}

/// Bounded inspection without trust or integrity assertions.
#[wasm_bindgen(js_name=inspectDocument)]
pub fn inspect_document(bytes: &[u8], format: &str, settings: &str) -> Result<(), JsError> {
    crate::assessment::inspect_document(bytes, format, settings).map_err(error)
}
/// Independent signature, trust, policy, XSD and profile evidence.
#[wasm_bindgen(js_name=assessXml)]
pub fn assess_xml(source: &str, settings: &str) -> Result<String, JsError> {
    crate::assessment::assess_xml(source, settings).map_err(error)
}
/// Assess COSE with the original protected headers, payload and external AAD.
#[wasm_bindgen(js_name=assessCose)]
pub fn assess_cose(bytes: &[u8], aad: &[u8], settings: &str) -> Result<String, JsError> {
    crate::assessment::assess_cose(bytes, aad, settings).map_err(error)
}

/// Classify one decimal reading with an external scalar rule.
#[wasm_bindgen(js_name=decide)]
pub fn decide(
    rule: &str,
    value: &str,
    unit: &str,
    expanded: Option<String>,
) -> Result<String, JsError> {
    crate::assessment::decide(rule, value, unit, expanded.as_deref())
        .map(str::to_owned)
        .map_err(error)
}

/// Test tolerance and acceptance independently for a JSON array of decimal strings.
#[wasm_bindgen(js_name=decideJoint)]
pub fn decide_joint(rule: &str, point: &str) -> Result<String, JsError> {
    crate::assessment::decide_joint(rule, point).map_err(error)
}

/// Estimate joint risks from samples or a seeded Gaussian model.
#[wasm_bindgen(js_name=assessJoint)]
pub fn assess_joint(settings: &str) -> Result<String, JsError> {
    crate::assessment::assess_joint(settings).map_err(error)
}

/// Return canonical XML with new statements in an unsigned draft.
#[wasm_bindgen(js_name=issueStatements)]
pub fn issue_statements(xml: &str, rule: &str) -> Result<String, JsError> {
    crate::assessment::issue_statements(xml, rule).map_err(error)
}

/// Check XML statements against the externally agreed rule.
#[wasm_bindgen(js_name=checkStatements)]
pub fn check_statements(xml: &str, rule: &str) -> Result<String, JsError> {
    crate::assessment::check_statements(xml, rule).map_err(error)
}

/// Check mCBOR-DCC statements against the externally agreed rule.
#[wasm_bindgen(js_name=checkMcborStatements)]
pub fn check_mcbor_statements(bytes: &[u8], rule: &str) -> Result<String, JsError> {
    crate::assessment::check_mcbor_statements(bytes, rule).map_err(error)
}

/// Count direct XMLDSig blocks after bounded XML parsing, independently of XSD.
#[wasm_bindgen(js_name = xmlSignatureCount)]
pub fn xml_signature_count(source: &str) -> Result<usize, JsError> {
    let doc = crate::certificate::document(source, crate::Limits::default()).map_err(error)?;
    Ok(doc
        .root_element()
        .children()
        .filter(|n| n.has_tag_name(("http://www.w3.org/2000/09/xmldsig#", "Signature")))
        .count())
}

#[wasm_bindgen(js_name = validateXml)]
pub fn validate_xml(source: &str) -> Result<(), JsError> {
    schema::validate(source).map_err(error)
}

#[wasm_bindgen(js_name = validateSchematron)]
pub fn validate_schematron(source: &str) -> Result<String, JsError> {
    let report = schematron::validate(source).map_err(error)?;
    let findings: Vec<_> = report
        .findings
        .iter()
        .map(|f| {
            json!({
                "id":f.id,"role":f.role.as_str(),"location":f.location,"message":f.message
            })
        })
        .collect();
    Ok(json!({"isValid":report.is_valid(),"findings":findings}).to_string())
}

#[wasm_bindgen(js_name = canonicalXml)]
pub fn canonical_xml(source: &str) -> Result<String, JsError> {
    Document::parse(source)
        .and_then(|d| d.to_canonical_xml())
        .map_err(error)
}

#[wasm_bindgen(js_name = encodeMcbor)]
pub fn encode_mcbor(source: &str) -> Result<Vec<u8>, JsError> {
    Document::parse(source)
        .and_then(|d| d.to_mcbor())
        .map_err(error)
}

#[wasm_bindgen(js_name = decodeMcbor)]
pub fn decode_mcbor(bytes: &[u8]) -> Result<String, JsError> {
    McborDocument::from_mcbor(bytes)
        .and_then(|d| d.to_canonical_xml())
        .map_err(error)
}

fn report(r: Report) -> String {
    let algorithms: Vec<_> = r.signatures.iter().map(|s| s.algorithm.name()).collect();
    json!({"valid":r.valid(),"integrity":r.integrity,"authenticated":r.authenticated,
        "schemaValid":r.schema_valid,"algorithms":algorithms})
    .to_string()
}

/// Verify original XML bytes using embedded public keys for integrity only.
#[wasm_bindgen(js_name = verifyXml)]
pub fn verify_xml(source: &str) -> Result<String, JsError> {
    xml::verify(
        source,
        Options {
            trust: Trust::Embedded,
            ..Default::default()
        },
    )
    .map(report)
    .map_err(error)
}
/// Verify the original COSE_Sign envelope and external authenticated data.
#[wasm_bindgen(js_name = verifyCose)]
pub fn verify_cose(bytes: &[u8], aad: &[u8]) -> Result<String, JsError> {
    cose::verify(
        bytes,
        aad,
        Options {
            trust: Trust::Embedded,
            ..Default::default()
        },
    )
    .map(report)
    .map_err(error)
}
/// Preview XML after checking integrity. The embedded key does not establish trust.
#[wasm_bindgen(js_name = previewCose)]
pub fn preview_cose(bytes: &[u8], aad: &[u8]) -> Result<String, JsError> {
    let (r, payload) = cose::verify_inner(
        bytes,
        aad,
        Options {
            trust: Trust::Embedded,
            ..Default::default()
        },
    )
    .map_err(error)?;
    if !r.valid() {
        return Err(JsError::new("Invalid COSE signature or payload"));
    }
    decode_mcbor(&payload)
}

/// Public key supplied independently of the untrusted document.
#[wasm_bindgen]
pub struct TrustedKey(VerificationKey);
#[wasm_bindgen]
impl TrustedKey {
    #[wasm_bindgen(constructor)]
    pub fn new(algorithm: &str, spki: &[u8]) -> Result<TrustedKey, JsError> {
        VerificationKey::from_spki(algorithm.parse().map_err(error)?, spki)
            .map(Self)
            .map_err(error)
    }
    /// Return the exact authenticated payload after checking this pin.
    #[wasm_bindgen(js_name = openCose)]
    pub fn open_cose(&self, bytes: &[u8], aad: &[u8]) -> Result<Vec<u8>, JsError> {
        cose::open(bytes, aad, self.options())
            .map(|(_, payload)| payload)
            .map_err(error)
    }
    #[wasm_bindgen(js_name = verifyXml)]
    pub fn verify_xml(&self, source: &str) -> Result<String, JsError> {
        xml::verify(source, self.options())
            .map(report)
            .map_err(error)
    }
    #[wasm_bindgen(js_name = verifyCose)]
    pub fn verify_cose(&self, bytes: &[u8], aad: &[u8]) -> Result<String, JsError> {
        cose::verify(bytes, aad, self.options())
            .map(report)
            .map_err(error)
    }
}
impl TrustedKey {
    fn options(&self) -> Options<'_> {
        Options {
            trust: Trust::Pinned(std::slice::from_ref(&self.0)),
            ..Default::default()
        }
    }
}

/// Signing handle. Only generateExportable opts into encrypted private export.
#[wasm_bindgen]
pub struct Signer(SigningKey, bool);
#[wasm_bindgen]
impl Signer {
    #[wasm_bindgen(constructor)]
    pub fn new(algorithm: &str) -> Result<Signer, JsError> {
        SigningKey::generate(algorithm.parse::<Algorithm>().map_err(error)?)
            .map(|key| Self(key, false))
            .map_err(error)
    }
    /// Generate a fresh key for encrypted transfer. No plaintext export is exposed.
    #[wasm_bindgen(js_name = generateExportable)]
    pub fn generate_exportable(algorithm: &str) -> Result<Signer, JsError> {
        SigningKey::generate(algorithm.parse().map_err(error)?)
            .map(|key| Self(key, true))
            .map_err(error)
    }
    /// PBES2 with PBKDF2-HMAC-SHA256 and AES-256-CBC. Defaults to 600,000
    /// iterations. Low work factors are only appropriate for disposable test keys.
    #[wasm_bindgen(js_name = exportEncryptedPkcs8PrivateKeyPem)]
    pub fn export_encrypted(
        &self,
        password: String,
        iterations: Option<f64>,
    ) -> Result<String, JsError> {
        let password = zeroize::Zeroizing::new(password);
        if !self.1 {
            return Err(JsError::new("Private export not enabled"));
        }
        let count = iterations.unwrap_or(600_000.0);
        if count.fract() != 0.0 || !(1.0..=10_000_000.0).contains(&count) {
            return Err(JsError::new("Invalid iteration count"));
        }
        self.0
            .to_encrypted_pkcs8_pem_with_iterations(&password, count as u32)
            .map(|pem| pem.to_string())
            .map_err(|_| JsError::new("Encrypted key export failed"))
    }
    /// Import one encrypted PEM into a non-exportable handle. Check the
    /// returned SPKI against an independently trusted public key before use.
    #[wasm_bindgen(js_name = importEncryptedPkcs8PrivateKeyPem)]
    pub fn import_encrypted(
        algorithm: &str,
        pem: &str,
        password: String,
    ) -> Result<Signer, JsError> {
        let password = zeroize::Zeroizing::new(password);
        SigningKey::from_encrypted_pkcs8_pem(algorithm.parse().map_err(error)?, pem, &password)
            .map(|key| Self(key, false))
            .map_err(|_| JsError::new("Encrypted key import failed"))
    }
    pub fn spki(&self) -> Vec<u8> {
        self.0.verification_key().spki().to_vec()
    }
    #[wasm_bindgen(js_name = signXml)]
    pub fn sign_xml(&self, source: &str) -> Result<String, JsError> {
        xml::sign(source, &self.0, false).map_err(error)
    }
    /// Sign in co-signing mode, including the first signature in the set.
    #[wasm_bindgen(js_name = coSignXml)]
    pub fn co_sign_xml(&self, source: &str) -> Result<String, JsError> {
        xml::sign(source, &self.0, true).map_err(error)
    }
    /// Append without authenticating prior signers. Verify the complete envelope separately.
    #[wasm_bindgen(js_name = appendCose)]
    pub fn append_cose(&self, envelope: &[u8], aad: &[u8]) -> Result<Vec<u8>, JsError> {
        cose::append(
            envelope,
            &self.0,
            cose::SignOptions {
                aad,
                ..Default::default()
            },
        )
        .map_err(error)
    }
    #[wasm_bindgen(js_name = signCose)]
    pub fn sign_cose(&self, payload: &[u8], aad: &[u8]) -> Result<Vec<u8>, JsError> {
        cose::sign(
            payload,
            &self.0,
            cose::SignOptions {
                aad,
                ..Default::default()
            },
        )
        .map_err(error)
    }
}

#[wasm_bindgen(js_name = schemaVersion)]
pub fn schema_version() -> String {
    crate::SCHEMA_VERSION.to_owned()
}
