use super::{
    wire::{text, Writer, Xml},
    DCC, SI, XSI,
};
use crate::{certificate::document, dsi::Quantity, Error, Limits, Result};
use roxmltree::Node;

/// One wildcard element from a comment, custom XML block or MathML formula.
/// All element and attribute names keep their original namespace bindings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Extension(String);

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
            if (prefix, uri) == (Some("xsi"), XSI) && !source[n.range()].contains("xsi:") {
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
            if preserve {
                w.text(child.text().unwrap_or_default())?;
            }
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
    name: String,
    children: Vec<Column>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Column {
    name: String,
    value: String,
    children: Vec<Column>,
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
        let rows = if self.name == "realListXMLList" {
            row_count(&self.children)
        } else {
            rows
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
