use crate::reading::{text, SI};
use crate::{Error, Real, Result};
use roxmltree::{Document, Node, ParsingOptions};
use std::ops::Range;

/// The only supported PTB schema revision.
pub const SCHEMA_VERSION: &str = "3.4.0-rc.4";
const DCC: &str = "https://ptb.de/dcc";
const DS: &str = "http://www.w3.org/2000/09/xmldsig#";

/// Parsing bounds. Depth counts the certificate root as one level.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Maximum UTF-8 bytes.
    pub bytes: usize,
    /// Maximum DOM nodes including text and comments.
    pub nodes: u32,
    /// Maximum nested XML elements.
    pub depth: usize,
    /// Maximum supported readings in the results section.
    pub readings: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            bytes: 8 * 1024 * 1024,
            nodes: 100_000,
            depth: 128,
            readings: 10_000,
        }
    }
}

/// A version-pinned certificate with a typed scalar measurement projection.
/// Original XML is borrowed unchanged. Signatures are never authenticated by parsing.
#[derive(Debug)]
pub struct DigitalCalibrationCertificate<'a> {
    xml: &'a str,
    id: String,
    readings: Vec<Real>,
    ranges: Vec<Range<usize>>,
    signed: bool,
}

fn one<'a, 'input>(node: Node<'a, 'input>, name: &'static str) -> Result<Node<'a, 'input>> {
    let mut matching = node.children().filter(|n| n.has_tag_name((DCC, name)));
    let child = matching.next().ok_or(Error::Invalid(name))?;
    if matching.next().is_some() {
        return Err(Error::Invalid("duplicate singleton"));
    }
    Ok(child)
}

impl<'a> DigitalCalibrationCertificate<'a> {
    /// Parse the supported DCC profile offline. Use the PTB XSD separately for schema validity.
    pub fn parse(xml: &'a str) -> Result<Self> {
        Self::parse_with_limits(xml, Limits::default())
    }

    /// Parse without resolving entities, retrieving schemas or trusting embedded signatures.
    pub fn parse_with_limits(xml: &'a str, limits: Limits) -> Result<Self> {
        if xml.len() > limits.bytes {
            return Err(Error::Limit("XML bytes"));
        }
        let doc = Document::parse_with_options(
            xml,
            ParsingOptions {
                allow_dtd: false,
                entity_resolver: None,
                nodes_limit: limits.nodes,
            },
        )
        .map_err(Error::Xml)?;
        let root = doc.root_element();
        if !root.has_tag_name((DCC, "digitalCalibrationCertificate")) {
            return Err(Error::Invalid("DCC root"));
        }
        if root.attribute("schemaVersion") != Some(SCHEMA_VERSION) {
            return Err(Error::Unsupported("DCC schema version"));
        }
        let mut signed = false;
        let mut walk = vec![(root, 1usize)];
        while let Some((node, depth)) = walk.pop() {
            if depth > limits.depth {
                return Err(Error::Limit("XML depth"));
            }
            signed |= node.has_tag_name((DS, "Signature"));
            walk.extend(
                node.children()
                    .filter(Node::is_element)
                    .map(|child| (child, depth + 1)),
            );
        }
        let admin = one(root, "administrativeData")?;
        let core = one(admin, "coreData")?;
        let id = text(one(core, "uniqueIdentifier")?)?;
        let results = one(root, "measurementResults")?;
        if admin.range().start >= results.range().start {
            return Err(Error::Invalid("section order"));
        }
        let mut certificate = Self {
            xml,
            id,
            readings: vec![],
            ranges: vec![],
            signed,
        };
        for group in results
            .children()
            .filter(|n| n.has_tag_name((DCC, "measurementResult")))
        {
            let entries = one(group, "results")?;
            let start = certificate.readings.len();
            for entry in entries
                .children()
                .filter(|n| n.has_tag_name((DCC, "result")))
            {
                let data = one(entry, "data")?;
                let before = certificate.readings.len();
                // Only follow the declared data/list/quantity path. A similarly named
                // element in remarks, embedded XML or a signature object is not a reading.
                let mut pending = vec![data];
                while let Some(parent) = pending.pop() {
                    let quantity = parent.has_tag_name((DCC, "quantity"));
                    let mut count = 0;
                    for child in parent.children().rev().filter(Node::is_element) {
                        if child.has_tag_name((DCC, "name"))
                            || child.has_tag_name((DCC, "description"))
                            || child.has_tag_name((DCC, "dateTime"))
                            || child.has_tag_name((DCC, "dateTimeXMLList"))
                        {
                            continue;
                        }
                        count += 1;
                        if !quantity
                            && (child.has_tag_name((DCC, "list"))
                                || child.has_tag_name((DCC, "quantity")))
                        {
                            pending.push(child);
                        } else if quantity && child.has_tag_name((SI, "real")) {
                            if certificate.readings.len() >= limits.readings {
                                return Err(Error::Limit("readings"));
                            }
                            certificate.readings.push(Real::parse(child)?);
                            certificate.ranges.push(child.range());
                        } else {
                            return Err(Error::Unsupported("result payload"));
                        }
                    }
                    if count == 0 || (quantity && count != 1) {
                        return Err(Error::Invalid("measurement payload count"));
                    }
                }
                if certificate.readings.len() == before {
                    return Err(Error::Invalid("empty result"));
                }
            }
            if certificate.readings.len() == start {
                return Err(Error::Invalid("empty measurement result"));
            }
        }
        if certificate.readings.is_empty() {
            return Err(Error::Invalid("missing measurements"));
        }
        Ok(certificate)
    }

    /// DCC administrative identifier with XML entities resolved.
    pub fn identifier(&self) -> &str {
        &self.id
    }

    /// Scalar readings in XML document order.
    pub fn readings(&self) -> &[Real] {
        &self.readings
    }

    /// True for a present XMLDSig element, regardless of trust or validity.
    pub fn has_signature(&self) -> bool {
        self.signed
    }

    /// Unchanged input, including whitespace, namespaces and attachments.
    pub fn as_xml(&self) -> &'a str {
        self.xml
    }

    /// Write a new unsigned document, changing only one si:real subtree.
    pub fn with_reading(&self, index: usize, reading: &Real) -> Result<String> {
        if self.signed {
            return Err(Error::Unsupported("editing signed XML"));
        }
        let range = self
            .ranges
            .get(index)
            .ok_or(Error::Invalid("reading index"))?;
        let mut xml = self.xml.to_owned();
        xml.replace_range(range.clone(), &reading.to_xml());
        Ok(xml)
    }
}
