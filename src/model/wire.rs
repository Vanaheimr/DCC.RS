use super::{DCC, DS, ROOT, SI, XSI};
use crate::{Error, Limits, Result};
use roxmltree::Node;

pub(super) trait Xml: Sized {
    fn read(n: Node<'_, '_>) -> Result<Self>;
    fn write(&self, w: &mut Writer, tag: &str) -> Result<()>;
}

pub(super) fn text(n: Node<'_, '_>) -> String {
    n.children()
        .filter(Node::is_text)
        .filter_map(|t| t.text())
        .collect()
}

impl Xml for String {
    fn read(n: Node<'_, '_>) -> Result<Self> {
        Ok(text(n))
    }
    fn write(&self, w: &mut Writer, tag: &str) -> Result<()> {
        w.begin(tag)?;
        let start = w.open()?;
        w.text(self)?;
        w.end(tag, start)
    }
}

pub(super) struct Writer<'a> {
    output: String,
    limits: Limits,
    depth: usize,
    signatures: &'a [&'a str],
}

impl<'a> Writer<'a> {
    pub fn new(limits: Limits, signatures: &'a [&'a str]) -> Self {
        Self {
            output: String::new(),
            limits,
            depth: 0,
            signatures,
        }
    }
    pub fn finish(self) -> String {
        self.output
    }
    pub fn raw(&mut self, s: &str) -> Result<()> {
        if s.len() > self.limits.bytes - self.output.len() {
            return Err(Error::Limit("XML bytes"));
        }
        self.output.push_str(s);
        Ok(())
    }
    fn escape(&mut self, s: &str, attr: bool) -> Result<()> {
        let mut start = 0;
        for (i, c) in s.char_indices() {
            let replacement = match c {
                '&' => "&amp;",
                '<' => "&lt;",
                '>' => "&gt;",
                '\r' => "&#xD;",
                '"' if attr => "&quot;",
                '\t' if attr => "&#x9;",
                '\n' if attr => "&#xA;",
                _ => continue,
            };
            self.raw(&s[start..i])?;
            self.raw(replacement)?;
            start = i + c.len_utf8();
        }
        self.raw(&s[start..])
    }
    pub fn text(&mut self, s: &str) -> Result<()> {
        self.escape(s, false)
    }
    pub fn attr(&mut self, name: &str, s: &str) -> Result<()> {
        self.raw(" ")?;
        self.raw(name)?;
        self.raw("=\"")?;
        self.escape(s, true)?;
        self.raw("\"")
    }
    pub fn root_namespaces(&mut self, location: Option<&str>) -> Result<()> {
        self.attr("xmlns:dcc", DCC)?;
        self.attr("xmlns:si", SI)?;
        if location.is_some() {
            self.attr("xmlns:xsi", XSI)?;
        }
        if self.signatures.iter().any(|s| {
            s.starts_with("<ds:Signature")
                && !s.split('>').next().unwrap_or("").contains("xmlns:ds=")
        }) {
            self.attr("xmlns:ds", DS)?;
        }
        if let Some(hint) = location {
            self.attr("xsi:schemaLocation", hint)?;
        }
        Ok(())
    }
    pub fn begin(&mut self, tag: &str) -> Result<()> {
        if self.depth >= self.limits.depth {
            return Err(Error::Limit("XML depth"));
        }
        if tag == ROOT && self.depth == 0 {
            self.raw("<?xml version=\"1.0\" encoding=\"UTF-8\"?>")?;
        }
        self.depth += 1;
        self.raw("<")?;
        self.raw(tag)
    }
    pub fn open(&mut self) -> Result<usize> {
        self.raw(">")?;
        Ok(self.output.len())
    }
    pub fn end(&mut self, tag: &str, start: usize) -> Result<()> {
        self.depth -= 1;
        if tag == ROOT && self.depth == 0 {
            for s in self.signatures {
                self.raw(s)?;
            }
        }
        if self.output.len() == start {
            self.output.pop();
            return self.raw("/>");
        }
        self.raw("</")?;
        self.raw(tag)?;
        self.raw(">")
    }
}
