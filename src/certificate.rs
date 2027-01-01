use crate::reading::{text, SI};
use crate::{dsi::Quantity, Error, Real, Result};
use roxmltree::{Document, Node, ParsingOptions};
use std::ops::Range;

/// The only supported PTB schema revision.
pub const SCHEMA_VERSION: &str = "3.4.0-rc.4";
const DCC: &str = "https://ptb.de/dcc";
const DS: &str = "http://www.w3.org/2000/09/xmldsig#";

/// Parsing bounds. Depth counts the certificate root as one level.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Limits {
    /// Maximum UTF-8 bytes.
    pub bytes: usize,
    /// Maximum input length in UTF-16 code units, before XML normalization.
    pub input_length: usize,
    /// Maximum element count including the root.
    pub elements: usize,
    /// Maximum attributes on one element, including namespace declarations.
    pub attributes: usize,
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
            input_length: 16 * 1024 * 1024,
            elements: 250_000,
            attributes: 128,
            nodes: 100_000,
            depth: 128,
            readings: 10_000,
        }
    }
}

/// A version-pinned certificate with a typed measurement projection.
/// Original XML is borrowed unchanged. Signatures are never authenticated by parsing.
#[derive(Debug)]
pub struct DigitalCalibrationCertificate<'a, T = Real> {
    xml: &'a str,
    id: String,
    readings: Vec<T>,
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

// Enforce wire limits before allocating the DOM. roxmltree exposes inherited
// namespaces, so it cannot count the declarations present on each start tag.
pub(crate) fn check_xml(xml: &str, limits: Limits) -> Result<()> {
    use quick_xml::{events::Event, Reader};
    if xml.len() > limits.bytes {
        return Err(Error::Limit("XML bytes"));
    }
    if xml.len() > limits.input_length && xml.encode_utf16().count() > limits.input_length {
        return Err(Error::Limit("XML length"));
    }
    let mut reader = Reader::from_str(xml);
    let mut depth = 0usize;
    let mut elements = 0;
    loop {
        let event = reader
            .read_event()
            .map_err(|_| Error::Invalid("XML syntax"))?;
        match &event {
            Event::Start(tag) | Event::Empty(tag) => {
                elements += 1;
                if depth >= limits.depth {
                    return Err(Error::Limit("XML depth"));
                }
                if elements > limits.elements {
                    return Err(Error::Limit("XML elements"));
                }
                if tag
                    .attributes()
                    .with_checks(false)
                    .nth(limits.attributes)
                    .is_some()
                {
                    return Err(Error::Limit("XML attributes"));
                }
                depth += usize::from(matches!(event, Event::Start(_)));
            }
            Event::End(_) => depth = depth.checked_sub(1).ok_or(Error::Invalid("XML depth"))?,
            Event::Eof => return Ok(()),
            _ => {}
        }
    }
}

pub(crate) fn document(xml: &str, limits: Limits) -> Result<Document<'_>> {
    check_xml(xml, limits)?;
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
    let mut walk = vec![(root, 1usize)];
    while let Some((node, depth)) = walk.pop() {
        if depth > limits.depth {
            return Err(Error::Limit("XML depth"));
        }

        walk.extend(
            node.children()
                .filter(Node::is_element)
                .map(|child| (child, depth + 1)),
        );
    }
    Ok(doc)
}

impl<'a> DigitalCalibrationCertificate<'a> {
    /// Parse the scalar profile offline. Use [crate::model::Document] for the XSD-validated envelope.
    pub fn parse(xml: &'a str) -> Result<Self> {
        Self::parse_with_limits(xml, Limits::default())
    }

    /// Parse without resolving entities, retrieving schemas or trusting embedded signatures.
    pub fn parse_with_limits(xml: &'a str, limits: Limits) -> Result<Self> {
        Self::project(xml, limits, false, |node, budget| {
            if !node.has_tag_name((SI, "real")) {
                return Err(Error::Unsupported("non-real quantity in scalar profile"));
            }
            *budget = budget.checked_sub(1).ok_or(Error::Limit("readings"))?;
            Real::parse(node)
        })
    }

    /// Parse the full supported D-SI result profile, including lists and complex quantities.
    pub fn parse_quantities(xml: &'a str) -> Result<DigitalCalibrationCertificate<'a, Quantity>> {
        Self::parse_quantities_with_limits(xml, Limits::default())
    }

    /// Parse D-SI quantities with a shared point budget across all results.
    pub fn parse_quantities_with_limits(
        xml: &'a str,
        limits: Limits,
    ) -> Result<DigitalCalibrationCertificate<'a, Quantity>> {
        DigitalCalibrationCertificate::project(xml, limits, true, Quantity::read)
    }
}

impl<'a, T> DigitalCalibrationCertificate<'a, T> {
    fn project(
        xml: &'a str,
        limits: Limits,
        allow_context: bool,
        read: impl Fn(Node<'_, '_>, &mut usize) -> Result<T>,
    ) -> Result<Self> {
        let doc = document(xml, limits)?;
        let mut budget = limits.readings;
        let signed = doc
            .descendants()
            .any(|node| node.has_tag_name((DS, "Signature")));
        let root = doc.root_element();
        if !root.has_tag_name((DCC, "digitalCalibrationCertificate")) {
            return Err(Error::Invalid("DCC root"));
        }
        if root.attribute("schemaVersion") != Some(SCHEMA_VERSION) {
            return Err(Error::Unsupported("DCC schema version"));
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
                            || (allow_context
                                && quantity
                                && (child.has_tag_name((DCC, "relativeUncertainty"))
                                    || child.has_tag_name((DCC, "uncertainties"))))
                        {
                            continue;
                        }
                        count += 1;
                        if !quantity
                            && (child.has_tag_name((DCC, "list"))
                                || child.has_tag_name((DCC, "quantity")))
                        {
                            pending.push(child);
                        } else if allow_context && !quantity && child.has_tag_name((DCC, "refList"))
                        {
                            if child.children().filter(Node::is_element).any(|n| {
                                n.tag_name().namespace() != Some(DCC)
                                    || !matches!(
                                        n.tag_name().name(),
                                        "name" | "description" | "ref"
                                    )
                            }) {
                                return Err(Error::Invalid("reference list"));
                            }
                        } else if quantity
                            && child.tag_name().namespace() == Some(SI)
                            && matches!(
                                child.tag_name().name(),
                                "real"
                                    | "realInterval"
                                    | "hybrid"
                                    | "complex"
                                    | "constant"
                                    | "realListXMLList"
                                    | "complexListXMLList"
                                    | "list"
                            )
                        {
                            certificate.readings.push(read(child, &mut budget)?);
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

    /// True for a present XMLDSig element, regardless of trust or validity.
    pub fn has_signature(&self) -> bool {
        self.signed
    }

    /// Unchanged input, including whitespace, namespaces and attachments.
    pub fn as_xml(&self) -> &'a str {
        self.xml
    }
}

impl DigitalCalibrationCertificate<'_, Quantity> {
    /// Top-level D-SI result quantities, in document order through nested DCC lists.
    pub fn quantities(&self) -> &[Quantity] {
        &self.readings
    }

    /// Rebuild every D-SI result subtree from the model while retaining the DCC envelope.
    pub fn to_xml(&self) -> Result<String> {
        if self.signed {
            return Err(Error::Unsupported("editing signed XML"));
        }
        let mut out = String::with_capacity(self.xml.len());
        let mut offset = 0;
        for (q, range) in self.readings.iter().zip(&self.ranges) {
            out.push_str(&self.xml[offset..range.start]);
            out.push_str(&q.to_xml());
            offset = range.end;
        }
        out.push_str(&self.xml[offset..]);
        Ok(out)
    }

    /// Replace one D-SI result subtree. All bytes outside that subtree stay unchanged.
    pub fn with_quantity(&self, index: usize, value: &Quantity) -> Result<String> {
        if self.signed {
            return Err(Error::Unsupported("editing signed XML"));
        }
        let range = self
            .ranges
            .get(index)
            .ok_or(Error::Invalid("quantity index"))?;
        if matches!(
            value.name(),
            "realList" | "complexList" | "realIntervalXMLList"
        ) {
            return Err(Error::Invalid("quantity outside DCC result profile"));
        }
        let replacement = value.to_xml();
        // A caller can assemble lists and edit fields after parsing.
        Quantity::parse(&replacement)?;
        let mut xml = self.xml.to_owned();
        xml.replace_range(range.clone(), &replacement);
        Ok(xml)
    }
}

impl DigitalCalibrationCertificate<'_, Real> {
    /// Scalar readings in XML document order.
    pub fn readings(&self) -> &[Real] {
        &self.readings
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
