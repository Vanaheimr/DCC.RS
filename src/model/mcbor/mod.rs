//! Deterministic mCBOR-DCC v1 (self-described CBOR tag 55799).
//! XML signatures are opaque transport data. COSE envelopes must be
//! authenticated and unwrapped separately before decoding their payloads.
use super::{Certificate, Document, DS};
use crate::{certificate::document, Error, Limits, Result, SCHEMA_VERSION};
pub use metrological_cbor::DecodeLimits;
use metrological_cbor::{decode_with_options, encode, CborValue as V};
use std::collections::BTreeMap;

mod ast;
mod records;
mod si;
mod uncertainty;
mod values;
use values::*;

pub(super) fn canonical_number(token: &str) -> Result<String> {
    lexical(numeric(token)?)
}

/// Media type of an mCBOR-DCC payload.
pub const MEDIA_TYPE: &str = "application/vnd.ptb.dcc+cbor";
/// Self-described CBOR, RFC 8949.
pub const TAG: u64 = 55799;

/// Inclusive limits for the binary input and reconstructed certificate.
#[derive(Debug, Clone, Copy)]
pub struct Options {
    /// Structural CBOR bounds, including byte, item, string and bignum budgets.
    pub cbor: DecodeLimits,
    /// Bounds for XML serialization and XSD validation.
    pub xml: Limits,
    /// Separate input bounds for each opaque XML block before wrapping it.
    pub embedded_xml: Limits,
    /// Number of transported signature blocks.
    pub signatures: usize,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            cbor: DecodeLimits {
                max_input_bytes: Some(32 * 1024 * 1024),
                ..DecodeLimits::default()
            },
            xml: Limits::default(),
            embedded_xml: Limits::default(),
            signatures: 32,
        }
    }
}

/// A decoded, schema-checked certificate with its original signature blocks.
#[derive(Debug, Clone)]
pub struct McborDocument {
    body: Certificate,
    signatures: Vec<String>,
    signed: bool,
    validated_limits: Limits,
}

impl McborDocument {
    /// Decode exactly one deterministic v1 certificate.
    pub fn from_mcbor(bytes: &[u8]) -> Result<Self> {
        Self::from_mcbor_with_options(bytes, Options::default())
    }

    /// Parse UTF-8 XML or a self-described mCBOR-DCC certificate.
    pub fn parse_auto(bytes: &[u8]) -> Result<Self> {
        Self::parse_auto_with_options(bytes, Options::default())
    }

    /// Parse XML or mCBOR-DCC with inclusive wire budgets. COSE requires a
    /// separate, explicit inspection or verification step.
    pub fn parse_auto_with_options(bytes: &[u8], options: Options) -> Result<Self> {
        if options
            .cbor
            .max_input_bytes
            .is_some_and(|max| bytes.len() > max)
        {
            return Err(Error::Limit("CBOR input"));
        }
        if bytes.starts_with(&[0xd9, 0xd9, 0xf7]) {
            return Self::from_mcbor_with_options(bytes, options);
        }
        let xml = std::str::from_utf8(bytes).map_err(|_| Error::Invalid("UTF-8 DCC"))?;
        let source =
            Document::parse_with_limits(xml.strip_prefix('\u{feff}').unwrap_or(xml), options.xml)?;
        if source.signatures.len() > options.signatures {
            return Err(Error::Limit("XML signatures"));
        }
        // Wire limits on the XML input do not apply to a generated CBOR encoding.
        Self::from_mcbor(&source.to_mcbor()?)
    }

    /// Reject ambiguous representations, unknown fields and lossy reconstruction.
    pub fn from_mcbor_with_options(bytes: &[u8], options: Options) -> Result<Self> {
        let V::Tag(TAG, root) = decode_with_options(bytes, &options.cbor, true)? else {
            return Err(Error::Invalid("mCBOR-DCC tag"));
        };
        let mut map = fields(*root)?;
        if map.remove("format") != Some(text("mCBOR-DCC"))
            || map.remove("formatVersion") != Some(V::Int(1.into()))
        {
            return Err(Error::Invalid("mCBOR-DCC format or version"));
        }
        if map.get("schemaVersion") != Some(&text(SCHEMA_VERSION)) {
            return Err(Error::Unsupported("DCC schema version"));
        }
        let mut signatures = Vec::new();
        if let Some(raw) = map.remove("xmlSignatures") {
            let list = array(raw)?;
            if list.len() > options.signatures {
                return Err(Error::Limit("XML signatures"));
            }
            for item in list {
                let s = string(item)?;
                crate::certificate::check_xml(&s, options.embedded_xml)?;
                check_signature(&s, options.xml)?;
                signatures.push(s);
            }
        }
        let mut result = Self {
            signed: false,
            body: Certificate::unpack(object(map))?,
            signatures,
            validated_limits: options.xml,
        };
        // The parse below applies all XML limits and the full XSD once.
        // Require an exact reconstruction before exposing the immutable model.
        let xml = result.serialize(options.xml)?;
        let parsed = Document::parse_with_limits(&xml, options.xml)?;
        result.signed = parsed.signed;
        if parsed.signatures.len() != result.signatures.len()
            || parsed.body.serialize(options.xml, &parsed.signatures)? != xml
            || result.to_mcbor()? != bytes
        {
            return Err(Error::Invalid(
                "mCBOR-DCC is not a canonical model encoding",
            ));
        }
        Ok(result)
    }

    /// The typed certificate body.
    pub fn body(&self) -> &Certificate {
        &self.body
    }
    /// XMLDSig blocks as supplied, without a verification or trust verdict.
    pub fn signatures(&self) -> &[String] {
        &self.signatures
    }
    /// Return an editable model only for unsigned certificates.
    pub fn into_unsigned(self) -> Result<Certificate> {
        if self.signed {
            return Err(Error::Unsupported("editing signed XML"));
        }
        Ok(self.body)
    }
    fn serialize(&self, limits: Limits) -> Result<String> {
        self.body.serialize(
            limits,
            &self
                .signatures
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
        )
    }
    /// Emit the canonical XML profile, preserving signature bytes.
    pub fn to_canonical_xml(&self) -> Result<String> {
        let limits = Limits::default();
        let xml = self.serialize(limits)?;
        if self.validated_limits != limits {
            document(&xml, limits)?;
        }
        Ok(xml)
    }
    /// Rebuild deterministic bytes from the decoded model.
    pub fn to_mcbor(&self) -> Result<Vec<u8>> {
        self.body.encode_payload(&self.signatures)
    }
}

// Parse the block in its namespace context before allowing verbatim insertion.
// Requiring an exact element range excludes siblings, comments and envelope markup.
fn check_signature(s: &str, limits: Limits) -> Result<()> {
    let xml = format!(
        "<root xmlns:ds=\"{DS}\" xmlns:dcc=\"{}\" xmlns:si=\"{}\">{s}</root>",
        super::DCC,
        super::SI
    );
    let doc = document(&xml, limits)?;
    let first = doc
        .root_element()
        .first_element_child()
        .ok_or(Error::Invalid("XML signature"))?;
    if !first.has_tag_name((DS, "Signature")) || &xml[first.range()] != s {
        return Err(Error::Invalid("XML signature block"));
    }
    Ok(())
}

impl Certificate {
    fn encode_payload(&self, signatures: &[impl AsRef<str>]) -> Result<Vec<u8>> {
        let mut m = fields(self.pack()?)?;
        m.insert("format".into(), text("mCBOR-DCC"));
        m.insert("formatVersion".into(), V::Int(1.into()));
        if !signatures.is_empty() {
            m.insert(
                "xmlSignatures".into(),
                V::Array(signatures.iter().map(|s| text(s.as_ref())).collect()),
            );
        }
        Ok(encode(&V::Tag(TAG, Box::new(object(m))))?)
    }
}
impl Document<'_> {
    /// Encode a validated complete certificate, including canonical XML signatures.
    pub fn to_mcbor(&self) -> Result<Vec<u8>> {
        self.to_mcbor_with_options(Options {
            xml: self.limits,
            ..Options::default()
        })
    }
    /// Apply XML, signature and CBOR bounds when encoding.
    pub fn to_mcbor_with_options(&self, options: Options) -> Result<Vec<u8>> {
        if self.signatures.len() > options.signatures {
            return Err(Error::Limit("XML signatures"));
        }
        let xml = self.canonical_with_limits(options.xml)?;
        let bytes = self.body.encode_payload(&self.signatures)?;
        if self.signed {
            let restored =
                McborDocument::from_mcbor_with_options(&bytes, options)?.serialize(options.xml)?;
            if restored != xml {
                return Err(Error::Unsupported("signed XML changes in binary transport"));
            }
        } else {
            decode_with_options(&bytes, &options.cbor, true)?;
        }
        Ok(bytes)
    }
}

impl Certificate {
    /// Validate and encode an unsigned draft.
    pub fn to_mcbor(&self) -> Result<Vec<u8>> {
        self.to_canonical_xml()?;
        let bytes = self.encode_payload(&[] as &[&str])?;
        decode_with_options(&bytes, &Options::default().cbor, true)?;
        Ok(bytes)
    }
    /// Decode an unsigned certificate. Use [McborDocument] for XMLDSig transport.
    pub fn from_mcbor(bytes: &[u8]) -> Result<Self> {
        McborDocument::from_mcbor(bytes)?.into_unsigned()
    }
}
