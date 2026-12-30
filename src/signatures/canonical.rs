//! Exclusive canonicalization without comments, for the fixed whole-document profile.
use crate::{Error, Result};
use roxmltree::Node;
use std::collections::BTreeMap;

fn prefix(qname: &str) -> &str {
    qname.split_once(':').map_or("", |p| p.0)
}

struct Output {
    xml: String,
    limit: usize,
}
impl Output {
    fn push(&mut self, s: &str) -> Result<()> {
        if s.len() > self.limit - self.xml.len() {
            return Err(Error::Limit("canonical XML"));
        }
        self.xml.push_str(s);
        Ok(())
    }
    fn escape(&mut self, s: &str, attr: bool) -> Result<()> {
        let mut start = 0;
        for (i, b) in s.bytes().enumerate() {
            let entity = match b {
                b'&' => "&amp;",
                b'<' => "&lt;",
                b'>' if !attr => "&gt;",
                b'\r' => "&#xD;",
                b'"' if attr => "&quot;",
                b'\t' if attr => "&#x9;",
                b'\n' if attr => "&#xA;",
                _ => continue,
            };
            self.push(&s[start..i])?;
            self.push(entity)?;
            start = i + 1;
        }
        self.push(&s[start..])
    }

    fn element<'a>(
        &mut self,
        node: Node<'a, '_>,
        scope: &mut BTreeMap<&'a str, &'a str>,
        strip: bool,
    ) -> Result<()> {
        let xml = node.document().input_text();
        let name = xml[node.range()][1..]
            .split([' ', '\n', '\r', '\t', '/', '>'])
            .next()
            .unwrap();
        let mut visible =
            BTreeMap::from([(prefix(name), node.tag_name().namespace().unwrap_or(""))]);
        let mut attrs: Vec<_> = node.attributes().collect();
        attrs.sort_by_key(|a| (a.namespace().unwrap_or(""), a.name()));
        for a in &attrs {
            let p = prefix(&xml[a.range_qname()]);
            if !p.is_empty() && p != "xml" {
                visible.insert(p, a.namespace().unwrap_or(""));
            }
        }
        self.push("<")?;
        self.push(name)?;
        let mut restore = Vec::new();
        for (p, uri) in visible {
            if scope.get(p) == Some(&uri) {
                continue;
            }
            if !uri.is_empty()
                && !uri.split_once(':').is_some_and(|(scheme, _)| {
                    scheme.starts_with(|c: char| c.is_ascii_alphabetic())
                        && scheme
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"+.-".contains(&b))
                })
            {
                return Err(Error::Invalid("relative namespace"));
            }
            restore.push((p, scope.insert(p, uri)));
            self.push(" xmlns")?;
            if !p.is_empty() {
                self.push(":")?;
                self.push(p)?;
            }
            self.push("=\"")?;
            self.escape(uri, true)?;
            self.push("\"")?;
        }
        for a in attrs {
            self.push(" ")?;
            self.push(&xml[a.range_qname()])?;
            self.push("=\"")?;
            self.escape(a.value(), true)?;
            self.push("\"")?;
        }
        self.push(">")?;
        for child in node.children() {
            if child.is_text() {
                self.escape(child.text().unwrap_or(""), false)?;
            }
            if child.is_element() && !(strip && child.has_tag_name((super::xml::DS, "Signature"))) {
                self.element(child, scope, false)?;
            }
        }
        for (p, prev) in restore {
            if let Some(uri) = prev {
                scope.insert(p, uri);
            } else {
                scope.remove(p);
            }
        }
        self.push("</")?;
        self.push(name)?;
        self.push(">")
    }
}
pub(super) fn canonical(node: Node<'_, '_>, strip: bool, limit: usize) -> Result<String> {
    let mut out = Output {
        xml: String::new(),
        limit,
    };
    out.element(node, &mut BTreeMap::from([("", "")]), strip)?;
    Ok(out.xml)
}
