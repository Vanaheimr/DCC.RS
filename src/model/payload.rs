use super::{
    wire::{text, Writer, Xml},
    DCC, SI,
};
use crate::{certificate::document, dsi::Quantity, Error, Limits, Result};
use roxmltree::Node;

/// One wildcard element from a comment, custom XML block or MathML formula.
/// All element and attribute names keep their original namespace bindings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Extension(pub(super) String);

impl Extension {
    /// Import one standalone element without a DTD.
    pub fn parse(xml: &str) -> Result<Self> {
        Self::read(document(xml, Limits::default())?.root_element())
    }
    /// XML fragment for insertion into the canonical DCC namespace context.
    pub fn as_xml(&self) -> &str {
        &self.0
    }
    pub(super) fn read(n: Node<'_, '_>) -> Result<Self> {
        let mut w = Writer::new(Limits::default(), &[]);
        extension(n, &mut w, true)?;
        Ok(Self(w.finish()))
    }
}

// roxmltree coalesces adjacent text and CDATA into one logical node.
// The mCBOR XML AST retains their boundaries, including empty CDATA.
pub(super) fn segments(
    n: Node<'_, '_>,
    mut emit: impl FnMut(bool, &str) -> Result<()>,
) -> Result<()> {
    let source = n.document().input_text();
    let end = if let Some(next) = n.next_sibling() {
        next.range().start
    } else {
        let parent = n
            .parent_element()
            .ok_or(Error::Invalid("XML text parent"))?
            .range();
        parent.start
            + source[parent]
                .rfind("</")
                .ok_or(Error::Invalid("XML end tag"))?
    };
    let mut raw = &source[n.range().start..end];
    if !raw.contains("<![CDATA[") {
        return emit(false, n.text().unwrap_or_default());
    }
    loop {
        let (plain, tail) = raw
            .split_once("<![CDATA[")
            .map_or((raw, None), |(a, b)| (a, Some(b)));
        if !plain.is_empty() {
            let fragment = format!("<t>{plain}</t>");
            let doc = document(&fragment, Limits::default())?;
            emit(false, doc.root_element().text().unwrap_or_default())?;
        }
        let Some(tail) = tail else { return Ok(()) };
        let (data, rest) = tail.split_once("]]>").ok_or(Error::Invalid("CDATA"))?;
        emit(true, &data.replace("\r\n", "\n").replace('\r', "\n"))?;
        raw = rest;
    }
}

fn extension(n: Node<'_, '_>, w: &mut Writer, root: bool) -> Result<()> {
    let source = n.document().input_text();
    let tag = source[n.range()][1..]
        .split([' ', '\t', '\n', '\r', '>', '/'])
        .next()
        .ok_or(Error::Invalid("extension"))?;
    w.begin(tag)?;
    let parent = n.parent_element();
    for ns in n.namespaces() {
        let prefix = ns.name();
        let uri = ns.uri();
        if root {
            if matches!((prefix, uri), (Some("dcc"), DCC) | (Some("si"), SI)) {
                continue;
            }
            // A standalone extension needs the bindings it actually inherits,
            // not unrelated namespace declarations from the certificate.
            if parent.is_some_and(|p| p.lookup_namespace_uri(prefix) == Some(uri))
                && !match prefix {
                    Some(p) => source[n.range()].contains(&format!("{p}:")),
                    None => n.descendants().filter(Node::is_element).any(|e| {
                        e.tag_name().namespace() == Some(uri)
                            && source[e.range()][1..].starts_with(e.tag_name().name())
                    }),
                }
            {
                continue;
            }
        } else if parent.is_some_and(|p| p.lookup_namespace_uri(prefix) == Some(uri)) {
            continue;
        }
        w.attr(
            &prefix.map_or_else(|| "xmlns".into(), |p| format!("xmlns:{p}")),
            uri,
        )?;
    }
    if !root
        && n.default_namespace().is_none()
        && parent.is_some_and(|p| p.default_namespace().is_some())
    {
        w.attr("xmlns", "")?;
    }
    for a in n.attributes() {
        w.attr(&source[a.range_qname()], a.value())?;
    }
    let start = w.open()?;
    let preserve = n
        .ancestors()
        .find_map(|p| p.attribute(("http://www.w3.org/XML/1998/namespace", "space")))
        == Some("preserve")
        || !n.children().any(|c| c.is_element())
        || n.children()
            .any(|c| c.is_text() && !c.text().unwrap_or_default().trim().is_empty());
    for child in n.children() {
        if child.is_element() {
            extension(child, w, false)?;
        } else if child.is_text() {
            segments(child, |cdata, value| {
                if cdata {
                    w.raw(&format!("<![CDATA[{value}]]>"))
                } else if preserve {
                    w.text(value)
                } else {
                    Ok(())
                }
            })?;
        } else {
            w.raw(&source[child.range()])?;
        }
    }
    w.end(tag, start)
}

/// D-SI data in any ring. Lexical columns remain accessible even when
/// XSD-valid lengths or numeric ranges preclude a metrological projection.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SiContent {
    pub(super) name: String,
    pub(super) children: Vec<Column>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Column {
    // XML spells both the named area/volume units and their product forms
    // identically. Retain the received choice on the reading's value.
    pub(super) product_unit: bool,
    pub(super) name: String,
    pub(super) value: String,
    pub(super) children: Vec<Column>,
}

impl SiContent {
    /// D-SI type expressed as its element name, including for DCC coordinate fields.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Preserve lexical values for XSD-valid input outside the point projection.
    pub fn to_xml(&self) -> Result<String> {
        self.standalone(Limits::default())
    }

    /// Convert a typed D-SI quantity to a certificate field.
    pub fn from_quantity(q: &Quantity) -> Result<Self> {
        let xml = q.to_xml();
        Quantity::parse(&xml)?;
        Self::read(document(&xml, Limits::default())?.root_element())
    }
    /// Apply the typed D-SI point and column checks to this field.
    pub fn quantity(&self) -> Result<Quantity> {
        self.quantity_with_limits(Limits::default())
    }
    /// Project this field with explicit limits on XML and expanded readings.
    pub fn quantity_with_limits(&self, limits: Limits) -> Result<Quantity> {
        Quantity::parse_with_limits(&self.standalone(limits)?, limits)
    }

    fn standalone(&self, limits: Limits) -> Result<String> {
        if self.name.is_empty() {
            return Err(Error::Invalid("empty D-SI field"));
        }
        let mut w = Writer::new(limits, &[]);
        let tag = format!("si:{}", self.name);
        w.begin(&tag)?;
        w.attr("xmlns:si", SI)?;
        let start = w.open()?;
        for c in &self.children {
            c.write(&mut w, 0)?;
        }
        w.end(&tag, start)?;
        Ok(w.finish())
    }
}

fn quantity_name(local: &str) -> &str {
    match local {
        "positionCoordinate1"
        | "positionCoordinate2"
        | "positionCoordinate3"
        | "relativeUncertaintySingle" => "real",
        "relativeUncertaintyXmlList" => "realListXMLList",
        other => other,
    }
}

impl Xml for SiContent {
    fn read(n: Node<'_, '_>) -> Result<Self> {
        let name = quantity_name(n.tag_name().name());
        Ok(Self {
            name: name.to_owned(),
            children: columns(n),
        })
    }
    fn write(&self, w: &mut Writer, tag: &str) -> Result<()> {
        if self.name != quantity_name(tag.split_once(':').ok_or(Error::Invalid("D-SI tag"))?.1) {
            return Err(Error::Invalid("D-SI field type"));
        }
        w.begin(tag)?;
        let start = w.open()?;
        let rows = if self.name == "realListXMLList" {
            row_count(&self.children)
        } else {
            0
        };
        for c in &self.children {
            c.write(w, rows)?;
        }
        w.end(tag, start)
    }
}

fn columns(n: Node<'_, '_>) -> Vec<Column> {
    n.children()
        .filter(Node::is_element)
        .map(|child| Column {
            product_unit: false,
            name: child.tag_name().name().into(),
            value: text(child),
            children: columns(child),
        })
        .collect()
}

fn row_count(columns: &[Column]) -> usize {
    columns
        .iter()
        .find(|c| c.name == "valueXMLList")
        .map_or(0, |c| c.value.split_ascii_whitespace().count())
}

impl Column {
    fn write(&self, w: &mut Writer, rows: usize) -> Result<()> {
        let tag = format!("si:{}", self.name);
        w.begin(&tag)?;
        let start = w.open()?;
        let rows = match self.name.as_str() {
            "realListXMLList" => row_count(&self.children),
            // A completely shared uncertainty describes the list once. Expand
            // magnitudes only when a sibling has one entry per reading.
            "expandedUncXMLList"
            | "coverageIntervalXMLList"
            | "standardMUXMLList"
            | "expandedMUXMLList"
            | "coverageIntervalMUXMLList"
                if rows > 1
                    && self
                        .children
                        .iter()
                        .all(|c| c.value.split_ascii_whitespace().count() == 1) =>
            {
                1
            }
            _ => rows,
        };
        if self.children.is_empty() {
            self.write_values(w, rows)?;
        } else {
            for c in &self.children {
                c.write(w, rows)?;
            }
        }
        w.end(&tag, start)
    }

    fn write_values(&self, w: &mut Writer, rows: usize) -> Result<()> {
        // The compact measurement codec compares its reconstructed XML with
        // these columns. Apply the same decimal spelling to uncertainty
        // magnitudes and coverage parameters while preserving their scale.
        if matches!(
            self.name.as_str(),
            "value"
                | "valueStandardMU"
                | "valueExpandedMU"
                | "coverageFactor"
                | "coverageProbability"
                | "degreesOfFreedom"
        ) {
            if let Ok(value) = super::mcbor::canonical_number(&self.value) {
                return w.text(&value);
            }
        }
        if rows > 1 {
            let expand = matches!(
                self.name.as_str(),
                "valueStandardMUXMLList"
                    | "valueExpandedMUXMLList"
                    | "intervalMinXMLList"
                    | "intervalMaxXMLList"
                    | "standardUncXMLList"
                    | "uncertaintyXMLList"
            );
            let collapse = matches!(
                self.name.as_str(),
                "coverageFactorXMLList"
                    | "coverageProbabilityXMLList"
                    | "distributionXMLList"
                    | "distrParameter1XMLList"
                    | "distrParameter2XMLList"
                    | "degreesOfFreedomXMLList"
            );
            let mut values = self.value.split_ascii_whitespace();
            if let Some(first) = values.next() {
                if expand && values.clone().next().is_none() {
                    for i in 0..rows {
                        if i > 0 {
                            w.raw(" ")?;
                        }
                        w.text(first)?;
                    }
                    return Ok(());
                }
                if collapse && values.clone().count() + 1 == rows && values.all(|v| v == first) {
                    return w.text(first);
                }
            }
        }
        w.text(&self.value)
    }
}
