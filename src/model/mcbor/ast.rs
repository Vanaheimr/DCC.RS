//! The only arbitrary XML in a body is the schema's wildcard content.
//! Namespace names, attributes and child order are explicit wire fields.
use super::super::{wire::Writer, Extension, DCC, SI};
use super::*;
use roxmltree::Node;

impl Binary for Extension {
    fn pack(&self) -> Result<V> {
        let xml = format!(
            r#"<root xmlns:dcc="{DCC}" xmlns:si="{SI}">{}</root>"#,
            self.as_xml()
        );
        let doc = document(&xml, Limits::default())?;
        let root = doc
            .root_element()
            .first_element_child()
            .ok_or(Error::Invalid("XML extension"))?;
        element(root)
    }
    fn unpack(v: V) -> Result<Self> {
        let mut writer = Writer::new(Limits::default(), &[]);
        write_node(&mut writer, fields(v)?)?;
        Ok(Self(writer.finish()))
    }
}

fn named(raw: &str, ns: Option<&str>) -> Map {
    let mut m = Map::new();
    let local = if let Some((prefix, local)) = raw.split_once(':') {
        m.insert("prefix".into(), text(prefix));
        local
    } else {
        raw
    };
    if let Some(uri) = ns.filter(|s| !s.is_empty()) {
        m.insert("ns".into(), text(uri));
    }
    m.insert("name".into(), text(local));
    m
}
fn element(n: Node<'_, '_>) -> Result<V> {
    let source = n.document().input_text();
    let tag = source[n.range()][1..]
        .split([' ', '\n', '\r', '\t', '/', '>'])
        .next()
        .ok_or(Error::Invalid("XML element"))?;
    let mut m = named(tag, n.tag_name().namespace());
    let mut ns = Map::new();
    let parent = n.parent_element().ok_or(Error::Invalid("XML context"))?;
    for decl in n.namespaces() {
        if parent.lookup_namespace_uri(decl.name()) != Some(decl.uri()) {
            ns.insert(decl.name().unwrap_or("").into(), text(decl.uri()));
        }
    }
    if n.default_namespace().is_none() && parent.default_namespace().is_some() {
        ns.insert(String::new(), text(""));
    }
    if !ns.is_empty() {
        m.insert("nsDecls".into(), object(ns));
    }
    let mut attrs = Vec::new();
    for a in n.attributes() {
        let mut attr = named(&source[a.range_qname()], a.namespace());
        attr.insert("value".into(), text(a.value()));
        attrs.push(object(attr));
    }
    if !attrs.is_empty() {
        m.insert("attrs".into(), V::Array(attrs));
    }
    let mut children = Vec::new();
    for c in n.children() {
        let value = c.text().unwrap_or_default();
        let value = if c.is_element() {
            element(c)?
        } else if c.is_comment() {
            map([("comment", text(value))])
        } else if c.is_text() {
            super::super::payload::segments(c, |cdata, s| {
                children.push(if cdata {
                    map([("cdata", text(s))])
                } else {
                    text(s)
                });
                Ok(())
            })?;
            continue;
        } else {
            return Err(Error::Unsupported("XML processing instruction"));
        };
        children.push(value);
    }
    if !children.is_empty() {
        m.insert("children".into(), V::Array(children));
    }
    Ok(object(m))
}

fn name(s: String) -> Result<String> {
    // The full XML parser checks the Unicode name grammar and namespace bindings.
    if s.is_empty()
        || s.chars()
            .any(|c| c.is_ascii() && !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')))
    {
        return Err(Error::Invalid("XML name"));
    }
    Ok(s)
}
fn qname(m: &mut Map) -> Result<String> {
    let local = name(kind(m, "name")?)?;
    // The final canonical re-encoding checks the declared URI against the
    // resolved expanded name, including inherited bindings.
    m.remove("ns").map(string).transpose()?;
    match m.remove("prefix") {
        Some(p) => Ok(format!("{}:{local}", name(string(p)?)?)),
        None => Ok(local),
    }
}
fn write_node(w: &mut Writer, mut m: Map) -> Result<()> {
    let tag = qname(&mut m)?;
    w.begin(&tag)?;
    if let Some(ns) = m.remove("nsDecls") {
        // Keep the deterministic CBOR key order when restoring namespace
        // declarations. A lexical sort would reorder prefixes of different lengths.
        let V::Map(entries) = ns else {
            return Err(Error::Invalid("XML namespace map"));
        };
        for (prefix, uri) in entries {
            let prefix = string(prefix)?;
            let key = if prefix.is_empty() {
                "xmlns".into()
            } else {
                format!("xmlns:{}", name(prefix)?)
            };
            w.attr(&key, &string(uri)?)?;
        }
    }
    if let Some(attrs) = m.remove("attrs") {
        for a in array(attrs)? {
            let mut a = fields(a)?;
            w.attr(&qname(&mut a)?, &kind(&mut a, "value")?)?;
            empty(a)?;
        }
    }
    let start = w.open()?;
    if let Some(items) = m.remove("children") {
        for child in array(items)? {
            if let V::Text(s) = child {
                w.text(&s)?;
                continue;
            }
            let mut c = fields(child)?;
            if let Some(v) = c.remove("comment") {
                let s = string(v)?;
                if s.contains("--") || s.ends_with('-') {
                    return Err(Error::Invalid("XML comment"));
                }
                w.raw(&format!("<!--{s}-->"))?;
                empty(c)?;
            } else if let Some(v) = c.remove("cdata") {
                let s = string(v)?;
                if s.contains("]]>") {
                    return Err(Error::Invalid("CDATA"));
                }
                w.raw(&format!("<![CDATA[{s}]]>"))?;
                empty(c)?;
            } else {
                write_node(w, c)?;
            }
        }
    }
    empty(m)?;
    w.end(&tag, start)
}
