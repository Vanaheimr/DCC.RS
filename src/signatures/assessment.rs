//! Independent signature, trust, policy and DCC validation evidence.
use super::{cose, xml, Checks, Options, SignatureResult};
use crate::{mcbor::McborDocument, schema, schematron, Error, Result};

/// Result of checking the original signed bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Integrity {
    /// Every present signature verified.
    Valid,
    /// At least one signature failed.
    Invalid,
    /// No signature in the requested format.
    Unsigned,
    /// No usable key or no parseable envelope.
    NotChecked,
}
impl SignatureResult {
    /// A missing key is distinct from a cryptographic failure.
    pub fn integrity(&self) -> Integrity {
        if self.valid {
            Integrity::Valid
        } else if self.checked {
            Integrity::Invalid
        } else {
            Integrity::NotChecked
        }
    }
}

/// Domain checks to request alongside signature verification.
#[derive(Clone, Copy, Debug)]
pub struct Validation {
    /// Check the PTB schema. Implicit when Schematron is requested.
    pub schema: bool,
    /// Run the local profile after a successful schema check.
    pub schematron: bool,
}
impl Default for Validation {
    fn default() -> Self {
        Self {
            schema: true,
            schematron: true,
        }
    }
}

/// Evidence for one document. An absent check is never positive evidence.
#[derive(Debug)]
pub struct Verdict {
    /// Signature results in wire order.
    pub signers: Vec<SignatureResult>,
    /// Aggregate cryptographic result, independent of domain validation.
    pub integrity: Integrity,
    /// Every signature verified against an external trust source.
    pub authenticated: bool,
    /// Algorithm family requirement, evaluated only after integrity succeeds.
    pub policy: Option<bool>,
    /// PTB schema result if checked.
    pub schema: Option<bool>,
    /// Local profile report if checked.
    pub profile: Option<schematron::Report>,
}
impl Verdict {
    /// Both positive checks are required. A schema failure is decisive.
    pub fn domain_validity(&self) -> Option<bool> {
        match self.schema {
            Some(true) => self.profile.as_ref().map(schematron::Report::is_valid),
            other => other,
        }
    }
    /// Integrity, algorithm policy and requested document checks.
    pub fn all_valid(&self) -> bool {
        self.integrity == Integrity::Valid
            && self.policy == Some(true)
            && self.schema != Some(false)
            && self.domain_validity() != Some(false)
    }
    /// Strict acceptance requires complete positive domain and trust evidence.
    pub fn accepted(&self) -> bool {
        self.all_valid() && self.authenticated && self.domain_validity() == Some(true)
    }
    fn unchecked() -> Self {
        Self {
            signers: vec![],
            integrity: Integrity::NotChecked,
            authenticated: false,
            policy: None,
            schema: None,
            profile: None,
        }
    }
}

fn assess(
    checks: Checks<'_>,
    validation: Validation,
    xml: Option<&str>,
    schema: Option<bool>,
) -> Result<Verdict> {
    let limits = checks.options.limits.xml;
    let report = checks.finish(schema == Some(true));
    let integrity = if report.signatures.is_empty() {
        Integrity::Unsigned
    } else if report.integrity {
        Integrity::Valid
    } else if report
        .signatures
        .iter()
        .any(|s| s.integrity() == Integrity::Invalid)
    {
        Integrity::Invalid
    } else {
        Integrity::NotChecked
    };
    let profile = if validation.schematron && schema == Some(true) {
        Some(schematron::validate_with_limits(
            xml.ok_or(Error::Invalid("missing XML"))?,
            limits,
        )?)
    } else {
        None
    };
    Ok(Verdict {
        signers: report.signatures,
        integrity,
        authenticated: report.authenticated,
        policy: report.integrity.then_some(report.policy_satisfied),
        schema,
        profile,
    })
}

fn unavailable(e: Error) -> Result<Verdict> {
    if e.limit_code().is_some() {
        Err(e)
    } else {
        Ok(Verdict::unchecked())
    }
}

/// Assess XMLDSig on the supplied XML without normalizing or reissuing it.
pub fn assess_xml(source: &str, options: Options<'_>, validation: Validation) -> Result<Verdict> {
    let checks = match xml::evidence(source, options, true) {
        Ok(v) => v,
        Err(e) => return unavailable(e),
    };
    let schema = if validation.schema || validation.schematron {
        Some(
            match schema::validate_with_limits(source, options.limits.xml) {
                Ok(()) => true,
                Err(Error::Schema(_)) => false,
                Err(e) => return Err(e),
            },
        )
    } else {
        None
    };
    assess(checks, validation, Some(source), schema)
}

/// Assess an attached COSE_Sign or an unsigned mCBOR-DCC. A valid signature
/// can authenticate a payload which fails the pinned DCC schema.
pub fn assess_cose(
    bytes: &[u8],
    aad: &[u8],
    options: Options<'_>,
    validation: Validation,
) -> Result<Verdict> {
    let envelope = if bytes.starts_with(&[0xd9, 0xd9, 0xf7]) {
        None
    } else {
        match cose::envelope(bytes, options.limits) {
            Ok(v) => Some(v),
            Err(e) => return unavailable(e),
        }
    };
    // Bound the attached payload before any cryptographic work. A schema
    // failure remains independent of the signature on the original bytes.
    let payload = match &envelope {
        None => bytes,
        Some(object) => object
            .payload
            .as_deref()
            .ok_or(Error::Invalid("missing COSE payload"))?,
    };
    let requested = validation.schema || validation.schematron;
    let doc = match McborDocument::from_mcbor_with_options(payload, options.limits) {
        Ok(doc) => Some(doc),
        Err(Error::Schema(_) | Error::Unsupported("DCC schema version")) => None,
        Err(e) => return unavailable(e),
    };
    let checks = match envelope {
        None => Checks::new(options),
        Some(object) => match cose::evidence(object, aad, options, true) {
            Ok((checks, _)) => checks,
            Err(e) => return unavailable(e),
        },
    };
    let xml = if validation.schematron {
        doc.as_ref()
            .map(McborDocument::to_canonical_xml)
            .transpose()?
    } else {
        None
    };
    assess(
        checks,
        validation,
        xml.as_deref(),
        requested.then_some(doc.is_some()),
    )
}
