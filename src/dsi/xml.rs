//! Ordered D-SI field reader and serializer. Never retain source XML in the model.
use super::{Number, Unit};
use crate::{reading::SI, Error, Result};
use roxmltree::Node;
use std::fmt::Display;

/// A scalar or a compact XML list. A single shared entry stays a single entry on export.
#[derive(Clone, Debug)]
pub struct Column<T> {
    name: String,
    values: Vec<T>,
}
impl<T> Column<T> {
    pub(super) fn list(name: &str, values: Vec<T>) -> Self {
        Self {
            name: name.into(),
            values,
        }
    }
    pub(super) fn single(name: &'static str, value: T) -> Self {
        Self {
            name: name.to_owned(),
            values: vec![value],
        }
    }
    /// Local D-SI name including vocabulary or legacy spelling.
    pub fn name(&self) -> &str {
        &self.name
    }
    /// Entries in source order without expanding shared values.
    pub fn values(&self) -> &[T] {
        &self.values
    }
    /// Resolve a shared or per-row field within a series.
    pub fn at(&self, index: usize, rows: usize) -> Option<&T> {
        if index >= rows || (self.values.len() != 1 && self.values.len() != rows) {
            return None;
        }
        self.values
            .get(if self.values.len() == 1 { 0 } else { index })
    }
    pub(super) fn check(&self, n: usize) -> Result<()> {
        if self.values.len() != 1 && self.values.len() != n {
            return Err(Error::Invalid("column length"));
        }
        Ok(())
    }
}

pub(super) trait Token: Sized {
    fn parse_token(s: &str, name: &str) -> Result<Self>;
}
impl Token for Number {
    fn parse_token(s: &str, name: &str) -> Result<Self> {
        Self::field(s, name)
    }
}
impl Token for Unit {
    fn parse_token(s: &str, _: &str) -> Result<Self> {
        s.parse()
    }
}
impl Token for String {
    fn parse_token(s: &str, name: &str) -> Result<Self> {
        if matches!(
            name,
            "uniqueID" | "uniqueIDXMLList" | "inputQuantityID" | "correlatedQuantityID"
        ) && (s.is_empty() || s.contains(char::is_whitespace))
        {
            return Err(Error::Invalid("quantity identifier"));
        }
        if matches!(
            name,
            "significantDigit"
                | "listSignificantDigit"
                | "listsignificantDigit"
                | "significantDigitXMLList"
        ) {
            let digits = s.strip_prefix(['+', '-']).unwrap_or(s);
            if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return Err(Error::Invalid("significant digits"));
            }
        }
        Ok(s.to_owned())
    }
}

pub(super) struct Fields<'a, 'i> {
    remaining: std::vec::IntoIter<Node<'a, 'i>>,
    compact: bool,
    column_limit: usize,
}
impl<'a, 'i> Fields<'a, 'i> {
    pub fn new(node: Node<'a, 'i>) -> Result<Self> {
        if node.tag_name().namespace() != Some(SI)
            || node.attributes().len() != 0
            || node
                .children()
                .any(|c| c.is_text() && !c.text().unwrap_or("").trim().is_empty())
        {
            return Err(Error::Invalid(
                "D-SI namespace, attributes or mixed content",
            ));
        }
        let mut children = Vec::new();
        for n in node.children().filter(Node::is_element) {
            if n.tag_name().namespace() != Some(SI) || n.attributes().len() != 0 {
                return Err(Error::Invalid("foreign D-SI child or attribute"));
            }
            children.push(n);
        }
        Ok(Self {
            remaining: children.into_iter(),
            column_limit: 100_000,
            compact: node.tag_name().name().ends_with("XMLList"),
        })
    }
    pub fn limit_points(&mut self, budget: usize) {
        self.column_limit = self.column_limit.min(budget);
    }
    pub fn scalar(&mut self) {
        self.compact = false;
    }
    pub fn peek(&self) -> &str {
        self.remaining
            .as_slice()
            .first()
            .map_or("", |x| x.tag_name().name())
    }
    pub fn matches(&self, name: &str) -> bool {
        if self.compact {
            self.peek().strip_suffix("XMLList") == Some(name)
        } else {
            self.peek() == name
        }
    }
    pub fn take(&mut self) -> Result<Node<'a, 'i>> {
        self.remaining
            .next()
            .ok_or(Error::Invalid("missing D-SI child"))
    }
    pub fn finish(self) -> Result<()> {
        if self.remaining.len() != 0 {
            return Err(Error::Invalid(
                "unexpected, repeated or out-of-order D-SI field",
            ));
        }
        Ok(())
    }
    pub fn required<T: Token>(&mut self, name: &'static str) -> Result<Column<T>> {
        self.optional(name)?.ok_or(Error::Invalid(name))
    }
    pub fn optional<T: Token>(&mut self, name: &str) -> Result<Option<Column<T>>> {
        if !self.matches(name) {
            return Ok(None);
        }
        self.column(self.compact).map(Some)
    }
    pub fn pid(&mut self, stem: &str) -> Result<Option<Column<String>>> {
        if self.matches(&format!("{stem}QUDT")) || self.matches(&format!("{stem}SIDF")) {
            return self.column(self.compact).map(Some);
        }
        Ok(None)
    }
    pub fn column<T: Token>(&mut self, list: bool) -> Result<Column<T>> {
        let n = self.take()?;
        if n.children().any(|x| x.is_element()) {
            return Err(Error::Invalid("nested D-SI scalar"));
        }
        let text: String = n
            .children()
            .filter(Node::is_text)
            .filter_map(|x| x.text())
            .collect();
        let name = n.tag_name().name();
        let mut values = Vec::new();
        if list {
            for s in text.split_ascii_whitespace() {
                if values.len() >= self.column_limit {
                    return Err(Error::Limit("readings"));
                }
                values.push(T::parse_token(s, name)?);
            }
            if values.is_empty() {
                return Err(Error::Invalid("empty D-SI list"));
            }
        } else {
            values.push(T::parse_token(&text, name)?);
        }
        Ok(Column {
            name: name.to_owned(),
            values,
        })
    }
}

pub(super) trait WriteXml {
    fn write(&self, out: &mut String);
}
impl<T: WriteXml> WriteXml for Option<T> {
    fn write(&self, out: &mut String) {
        if let Some(v) = self {
            v.write(out)
        }
    }
}
impl<T: WriteXml> WriteXml for Vec<T> {
    fn write(&self, out: &mut String) {
        for v in self {
            v.write(out)
        }
    }
}
impl<T: Display> WriteXml for Column<T> {
    fn write(&self, out: &mut String) {
        element(out, &self.name, |out| {
            for (i, v) in self.values.iter().enumerate() {
                if i != 0 {
                    out.push(' ');
                }
                for c in v.to_string().chars() {
                    match c {
                        '&' => out.push_str("&amp;"),
                        '<' => out.push_str("&lt;"),
                        '>' => out.push_str("&gt;"),
                        '\r' => out.push_str("&#13;"),
                        _ => out.push(c),
                    }
                }
            }
        });
    }
}
pub(super) fn element(out: &mut String, name: &str, body: impl FnOnce(&mut String)) {
    let root = out.is_empty();
    out.push_str("<si:");
    out.push_str(name);
    if root {
        out.push_str(" xmlns:si=\"");
        out.push_str(SI);
        out.push('"');
    }
    out.push('>');
    body(out);
    out.push_str("</si:");
    out.push_str(name);
    out.push('>');
}
