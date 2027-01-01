//! Owned DCC records generated from the pinned PTB schema.
//!
//! XML simple values are lexical strings. Optional complex children use
//! `Option<Box<T>>` and repeated children use `Vec<T>`. Repeating choices are
//! ordered enums. Validate drafts by calling [Certificate::to_canonical_xml].
//! [Document] keeps the original signature-bearing source separate from drafts.

use crate::{schema, Error, Limits, Result};
use roxmltree::Node;
use wire::{text, Writer, Xml};
pub mod mcbor;
mod payload;
mod wire;
pub use payload::{Extension, SiContent};

const DCC: &str = "https://ptb.de/dcc";
const SI: &str = "https://ptb.de/si";
const DS: &str = "http://www.w3.org/2000/09/xmldsig#";
const XSI: &str = "http://www.w3.org/2001/XMLSchema-instance";
const ROOT: &str = "dcc:digitalCalibrationCertificate";

include!(concat!(env!("OUT_DIR"), "/model.rs"));

/// A validated envelope, including zero or more original XMLDSig blocks.
/// Presence of an XML signature implies neither validity nor trust.
#[derive(Debug)]
pub struct Document<'a> {
    source: &'a str,
    body: Certificate,
    signatures: Vec<&'a str>,
    limits: Limits,
    signed: bool,
}

impl<'a> Document<'a> {
    /// Validate and parse all four rings, including non-measurement results.
    pub fn parse(xml: &'a str) -> Result<Self> {
        Self::parse_with_limits(xml, Limits::default())
    }

    /// Parse without resolving external resources. Reading budgets apply
    /// separately when projecting D-SI columns into measurement points.
    pub fn parse_with_limits(xml: &'a str, limits: Limits) -> Result<Self> {
        let doc = schema::checked_document(xml, limits)?;
        let root = doc.root_element();
        let body = Certificate::read(root)?;
        let signed = doc.descendants().any(|e| e.has_tag_name((DS, "Signature")));
        let signatures = root
            .children()
            .filter(|e| e.has_tag_name((DS, "Signature")))
            .map(|e| &xml[e.range()])
            .collect();
        Ok(Self {
            source: xml,
            body,
            signatures,
            limits,
            signed,
        })
    }

    /// The original XML, including whitespace. Use these bytes for verification.
    pub fn as_xml(&self) -> &'a str {
        self.source
    }

    /// Typed certificate body, excluding signatures.
    pub fn body(&self) -> &Certificate {
        &self.body
    }

    /// Original top-level XMLDSig blocks, in document order.
    pub fn signatures(&self) -> &[&'a str] {
        &self.signatures
    }

    /// Obtain the editable body of an unsigned document.
    pub fn into_unsigned(self) -> Result<Certificate> {
        if self.signed {
            return Err(Error::Unsupported("editing signed XML"));
        }
        Ok(self.body)
    }

    // XML declarations are outside the signed node set. The .NET XML writer
    // uses "utf-8". Compare the entire remaining document byte for byte.
    fn matches_canonical(&self, xml: &str) -> bool {
        const LOWER: &str = r#"<?xml version="1.0" encoding="utf-8"?>"#;
        const UPPER: &str = r#"<?xml version="1.0" encoding="UTF-8"?>"#;
        self.source == xml
            || self
                .source
                .strip_prefix(LOWER)
                .is_some_and(|body| xml.strip_prefix(UPPER) == Some(body))
    }

    /// Rebuild the canonical DCC wire representation. This is not XMLDSig C14N.
    /// A signed document that would change must be transported via [Self::as_xml].
    pub fn to_canonical_xml(&self) -> Result<String> {
        self.canonical_with_limits(self.limits)
    }

    fn canonical_with_limits(&self, limits: Limits) -> Result<String> {
        let xml = self.body.serialize(limits, &self.signatures)?;
        if xml == self.source {
            // The input already passed XSD. An encoder may request stricter limits.
            if limits != self.limits {
                crate::certificate::document(&xml, limits)?;
            }
        } else {
            schema::validate_with_limits(&xml, limits)?;
        }
        if self.signed && !self.matches_canonical(&xml) {
            return Err(Error::Unsupported("non-canonical signed XML"));
        }
        Ok(xml)
    }
}

impl Certificate {
    /// Start an unsigned certificate with the two required rings and pinned revision.
    pub fn new(
        administrative_data: AdministrativeData,
        measurement_results: MeasurementResultList,
    ) -> Self {
        Self {
            administrative_data,
            measurement_results,
            schema_version: crate::SCHEMA_VERSION.into(),
            ..Self::default()
        }
    }

    /// Serialize an unsigned draft in canonical DCC order and validate the result.
    pub fn to_canonical_xml(&self) -> Result<String> {
        self.to_canonical_xml_with_limits(Limits::default())
    }

    /// Enforce byte and depth bounds during writing, then validate the entire result.
    pub fn to_canonical_xml_with_limits(&self, limits: Limits) -> Result<String> {
        self.render(limits, &[])
    }

    fn render(&self, limits: Limits, signatures: &[&str]) -> Result<String> {
        let xml = self.serialize(limits, signatures)?;
        schema::validate_with_limits(&xml, limits)?;
        Ok(xml)
    }

    // Private writer only. Callers must validate the result or establish byte
    // identity with an already validated, immutable document.
    fn serialize(&self, limits: Limits, signatures: &[&str]) -> Result<String> {
        let mut writer = Writer::new(limits, signatures);
        self.write(&mut writer, ROOT)?;
        Ok(writer.finish())
    }
}
