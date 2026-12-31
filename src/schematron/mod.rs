//! Native predicates for the fixed Vanaheimr DCC 3.4.0-rc.4 Schematron profile.
//! No external XPath, stylesheet, schema or network resources are loaded.
use crate::{certificate::document, reading::SI as S, Error, Limits, Result, SCHEMA_VERSION};
use num_bigint::BigInt;
use roxmltree::Node;
use std::{
    collections::{HashMap, HashSet},
    sync::LazyLock,
};
mod exact;
mod measurement;
mod uncertainty;
const D: &str = "https://ptb.de/dcc";
const SCH: &str = "http://purl.oclc.org/dsdl/schematron";
/// Bundled source for independent XSLT 2.0 evaluation.
pub const PROFILE: &str = include_str!("../../schemas/dcc-3.4.0-rc.4.sch");

/// Severity assigned by the reviewed profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// Invalidates the profile.
    Error,
    /// Non-fatal observation.
    Warning,
    /// Successful report.
    Information,
}
impl Role {
    /// SVRL role string.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
            Self::Information => "information",
        }
    }
}
/// A single failed assertion or successful report. Repetitions are retained.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// Stable profile rule identifier.
    pub id: &'static str,
    /// Severity from the bundled rule.
    pub role: Role,
    /// Namespace-qualified absolute XPath with one-based sibling indexes.
    pub location: String,
    /// Whitespace-normalized profile message.
    pub message: &'static str,
}
/// Semantic report independent of XSD validity and signature trust.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    /// Every finding in document traversal order.
    pub findings: Vec<Finding>,
}
impl Report {
    /// True if no error-level assertion fired.
    pub fn is_valid(&self) -> bool {
        !self.findings.iter().any(|f| f.role == Role::Error)
    }
}

type Element<'a> = Node<'a, 'a>;
fn text(n: Element<'_>) -> String {
    n.descendants()
        .filter(Node::is_text)
        .filter_map(|t| t.text())
        .collect()
}
fn tokens(value: &str) -> impl Iterator<Item = &str> {
    value
        .split([' ', '\n', '\r', '\t'])
        .filter(|s| !s.is_empty())
}
fn norm(s: &str) -> String {
    tokens(s).collect::<Vec<_>>().join(" ")
}
fn local(n: Element<'_>) -> &str {
    n.tag_name().name()
}
fn children<'a>(n: Element<'a>, ns: &'static str) -> impl Iterator<Item = Element<'a>> {
    n.children()
        .filter(move |v| v.is_element() && v.tag_name().namespace() == Some(ns))
}
fn child<'a>(n: Element<'a>, ns: &str, name: &str) -> Option<Element<'a>> {
    n.children().find(|v| v.has_tag_name((ns, name)))
}
fn has(n: Element<'_>, ns: &str, name: &str) -> bool {
    child(n, ns, name).is_some()
}
fn is(n: Option<Element<'_>>, ns: &str, name: &str) -> bool {
    n.is_some_and(|x| x.has_tag_name((ns, name)))
}
fn fields(n: Element<'_>, names: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    for x in children(n, S).filter(|x| names.contains(&local(*x))) {
        out.extend(tokens(&text(x)).map(str::to_owned))
    }
    out
}
fn wrong(n: Element<'_>, size: usize) -> bool {
    let count = tokens(&text(n)).count();
    count != 1 && count != size
}
#[derive(Default)]
struct Profile {
    rules: HashMap<String, (Role, String)>,
    spacing: HashMap<String, String>,
    countries: HashSet<String>,
    languages: HashSet<String>,
}
static META: LazyLock<Profile> = LazyLock::new(|| {
    let doc = roxmltree::Document::parse(PROFILE).expect("bundled Schematron");
    let mut profile = Profile::default();
    for n in doc
        .descendants()
        .filter(|n| n.tag_name().namespace() == Some(SCH))
    {
        if local(n) == "let" {
            let target = match n.attribute("name") {
                Some("languages") => &mut profile.languages,
                Some("countries") => &mut profile.countries,
                _ => continue,
            };
            target.extend(
                tokens(n.attribute("value").unwrap().split('\'').nth(1).unwrap())
                    .map(str::to_owned),
            );
        }
        if !matches!(local(n), "assert" | "report") {
            continue;
        }
        let id = n.attribute("id").unwrap();
        let role = match n.attribute("role").unwrap() {
            "error" => Role::Error,
            "warning" => Role::Warning,
            "information" => Role::Information,
            _ => panic!("invalid bundled role"),
        };
        assert!(profile
            .rules
            .insert(id.into(), (role, norm(&text(n))))
            .is_none());
        if id.starts_with("SPACE-") {
            for c in n
                .parent()
                .unwrap()
                .attribute("context")
                .unwrap()
                .split(" | ")
                .filter(|s| !s.contains("/@"))
            {
                profile.spacing.insert(c.to_owned(), id.into());
            }
        }
    }
    assert_eq!(profile.rules.len(), 98);
    profile
});

#[derive(Default)]
struct Index {
    ids: HashSet<String>,
    refs: HashSet<String>,
    languages: HashSet<String>,
    units: HashSet<String>,
    identifiers: HashSet<String>,
}
impl Index {
    fn collect(root: Element<'_>) -> Self {
        let mut ix = Self::default();
        for n in root.descendants().filter(Node::is_element) {
            match n.tag_name().namespace() {
                Some(D) => {
                    if let Some(id) = n.attribute("id") {
                        ix.ids.insert(norm(id));
                    }
                    ix.refs
                        .extend(tokens(n.attribute("refId").unwrap_or("")).map(str::to_owned));
                    if local(n) == "usedLangCodeISO639_1" && is(n.parent(), D, "coreData") {
                        ix.languages.insert(text(n));
                    }
                    if local(n) == "nonSIUnit" && is(n.parent(), D, "statement") {
                        ix.units.insert(text(n));
                    }
                }
                Some(S) if matches!(local(n), "uniqueID" | "uniqueIDXMLList") => {
                    ix.identifiers.extend(tokens(&text(n)).map(str::to_owned))
                }
                _ => {}
            }
        }
        ix
    }
}
struct Findings<'a> {
    path: &'a str,
    rows: &'a mut Vec<Finding>,
    budget: &'a mut usize,
}
impl Findings<'_> {
    fn report(&mut self, code: &str) {
        self.add(code, None)
    }
    fn add(&mut self, code: &str, attr: Option<&str>) {
        let (id, (role, message)) = META.rules.get_key_value(code).expect("reviewed rule ID");
        let suffix = attr.map_or(String::new(), |a| format!("/@Q{{}}{a}"));
        *self.budget = self
            .budget
            .saturating_sub(self.path.len() + suffix.len() + message.len());
        if *self.budget > 0 {
            self.rows.push(Finding {
                id,
                role: *role,
                message,
                location: format!("{}{suffix}", self.path),
            });
        }
    }
}

fn context(n: Element<'_>, out: &mut Findings<'_>) {
    let parent = n.parent_element();
    let global = matches!(local(n), "measurementResult" | "measurementResults");
    let local_quantity = local(n) == "quantity"
        && is(parent, D, "data")
        && is(parent.and_then(|p| p.parent_element()), D, "result");
    let result = n
        .ancestors()
        .any(|a| a.has_tag_name((D, "measurementResults")))
        && !n.ancestors().any(|a| a.has_tag_name((D, "metaData")));
    let list = local(n) == "list" && result;
    let item = local(n) == "quantity" && is(parent, D, "list") && result;
    if !(global || local_quantity || list || item) {
        return;
    }
    for (code, field) in [
        ("METHOD", "usedMethods"),
        ("SOFTWARE", "usedSoftware"),
        ("CONDITION", "influenceConditions"),
    ] {
        if has(n, D, field) {
            let scope = if global {
                "GLOBAL"
            } else if local_quantity {
                "LOCAL"
            } else if list {
                "LIST"
            } else {
                "ITEM"
            };
            out.report(&format!("{code}-{scope}"));
        } else if local_quantity || list {
            let inherited = n.ancestors().skip(1).any(|a| {
                a.tag_name().namespace() == Some(D)
                    && (matches!(local(a), "measurementResults" | "measurementResult")
                        || list && local(a) == "list")
                    && has(a, D, field)
            });
            if !inherited
                && (local_quantity
                    || children(n, D).any(|q| local(q) == "quantity" && !has(q, D, field)))
            {
                out.report(&format!(
                    "{code}-{}MISSING",
                    if list { "LIST-" } else { "" }
                ));
            }
        }
    }
}

fn checked_date(value: &str) -> Result<Option<BigInt>> {
    let year = value
        .trim()
        .trim_start_matches('-')
        .split('-')
        .next()
        .unwrap_or_default();
    if year.len() > 4096 {
        return Err(Error::Limit("year digits"));
    }
    Ok(date(value))
}

fn date(value: &str) -> Option<BigInt> {
    let s = value.trim();
    let skip = usize::from(s.starts_with('-'));
    let end = s.get(skip..)?.find('-')? + skip;
    if !(4..=4096).contains(&(end - skip)) {
        return None;
    }
    let mut y = s[..end].parse::<BigInt>().ok()?;
    let rest = s.get(end + 1..)?;
    let m = rest.get(..2)?.parse::<i32>().ok()?;
    let d = rest.get(3..5)?.parse::<i32>().ok()?;
    if rest.get(2..3) != Some("-") || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let zone = rest.get(5..)?;
    let offset = if zone.is_empty() || zone == "Z" {
        0
    } else if zone.len() == 6 && zone.starts_with(['-', '+']) && zone.get(3..4) == Some(":") {
        let hours = zone.get(1..3)?.parse::<i32>().ok()?;
        let mins = zone.get(4..)?.parse::<i32>().ok()?;
        if hours > 14 || mins >= 60 || hours == 14 && mins != 0 {
            return None;
        }
        (hours * 60 + mins) * if zone.starts_with('-') { -1 } else { 1 }
    } else {
        return None;
    };
    if m < 3 {
        y -= 1
    }
    let era: BigInt = if y < 0.into() {
        (&y - 399) / 400
    } else {
        &y / 400
    };
    let year = y - &era * 400;
    let month = if m < 3 { m + 9 } else { m - 3 };
    Some(
        (era * 146097 + &year * 365 + &year / 4 - &year / 100 + (153 * month + 2) / 5 + d) * 1440
            - offset,
    )
}
fn release(value: &str) -> bool {
    let Some(rest) = value.strip_prefix(|c: char| c.is_ascii_alphabetic()) else {
        return false;
    };
    let parts = rest.strip_prefix(' ').unwrap_or(rest).split('.');
    parts.clone().count() <= 4
        && parts
            .into_iter()
            .all(|s| (1..=3).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_digit()))
}

fn dcc(
    n: Element<'_>,
    ix: &Index,
    langs: &mut HashSet<String>,
    out: &mut Findings<'_>,
) -> Result<()> {
    let parent = n.parent_element();
    if matches!(
        local(n),
        "measurementResults" | "measurementResult" | "quantity" | "list"
    ) {
        context(n, out)
    }
    if n.attribute("id")
        .is_some_and(|id| !ix.refs.contains(&norm(id)))
    {
        out.add("ID-UNUSED", Some("id"))
    }
    for (attr, space) in [("refId", "SPACE-REFID"), ("refType", "SPACE-REFTYPE")] {
        if let Some(s) = n.attribute(attr) {
            if attr == "refId" && tokens(s).any(|r| !ix.ids.contains(r)) {
                out.add("REF-UNKNOWN", Some(attr))
            }
            if s.is_empty() || s != norm(s) {
                out.add(space, Some(attr))
            }
        }
    }
    if local(n) != "content" {
        let mut seen = HashSet::new();
        let mut repeated = false;
        for lang in children(n, D)
            .filter(|v| local(*v) == "content")
            .filter_map(|v| v.attribute("lang"))
        {
            repeated |= !seen.insert(lang);
        }
        if !seen.is_empty() && ix.languages.iter().any(|s| !seen.contains(s.as_str())) {
            out.report("LANG-INCOMPLETE")
        }
        if repeated {
            out.report("LANG-REPEATED")
        }
    }
    match local(n) {
        "usedLangCodeISO639_1" => {
            let value = text(n);
            if !META.languages.contains(&value) {
                out.report("LANG-USED")
            }
            if !langs.insert(value) {
                out.report("LANG-DUPLICATE")
            }
        }
        "mandatoryLangCodeISO639_1" if !META.languages.contains(&text(n)) => {
            out.report("LANG-MANDATORY")
        }
        "countryCodeISO3166_1" if !META.countries.contains(&text(n)) => out.report("COUNTRY"),
        "content" => match n.attribute("lang") {
            Some(l) if !ix.languages.contains(l) => out.report("LANG-UNKNOWN"),
            None if !parent
                .and_then(|p| p.parent_element())
                .is_some_and(|g| ["name", "further", "referral"].iter().any(|s| has(g, D, s))) =>
            {
                out.report("LANG-ABSENT")
            }
            _ => {}
        },
        "endPerformanceDate" if is(parent, D, "coreData") => {
            let start = parent
                .and_then(|p| child(p, D, "beginPerformanceDate"))
                .map(|b| checked_date(&text(b)))
                .transpose()?
                .flatten();
            if !matches!((start,checked_date(&text(n))?),(Some(a),Some(b)) if a<=b) {
                out.report("DATE-ORDER")
            }
        }
        "release" if !release(&text(n)) => out.report("RELEASE"),
        "nonSIUnit" if !parent.is_some_and(|p| has(p, D, "nonSIDefinition")) => {
            out.report("UNIT-DEFINITION")
        }
        "nonSIDefinition" if !parent.is_some_and(|p| has(p, D, "nonSIUnit")) => {
            out.report("UNIT-NAME")
        }
        "relativeUncertainty" => uncertainty::relative(n, out)?,
        _ => {}
    }
    Ok(())
}

fn visit(
    n: Element<'_>,
    ix: &Index,
    langs: &mut HashSet<String>,
    path: &mut String,
    rows: &mut Vec<Finding>,
    budget: &mut usize,
) -> Result<()> {
    let mut out = Findings { path, rows, budget };
    let prefix = match n.tag_name().namespace() {
        Some(D) => {
            dcc(n, ix, langs, &mut out)?;
            "dcc:"
        }
        Some(S) => {
            measurement::evaluate(n, ix, &mut out)?;
            "si:"
        }
        _ => "",
    };
    if let Some(code) = META.spacing.get(&format!("{prefix}{}", local(n))) {
        let s = text(n);
        if s.is_empty() || s != norm(&s) {
            out.report(code)
        }
    }
    if *budget == 0 {
        return Err(Error::Limit("Schematron diagnostics"));
    }
    let mut positions = HashMap::new();
    let mut siblings = HashSet::new();
    for c in n.children().filter(Node::is_element) {
        let q = c.tag_name();
        let count = positions.entry((q.namespace(), q.name())).or_insert(0usize);
        *count += 1;
        let size = path.len();
        path.push_str(&format!(
            "/Q{{{}}}{}[{count}]",
            q.namespace().unwrap_or(""),
            q.name()
        ));
        visit(c, ix, &mut siblings, path, rows, budget)?;
        path.truncate(size);
    }
    Ok(())
}
/// Evaluate the fixed profile on original XML without requiring XSD validity.
pub fn validate(xml: &str) -> Result<Report> {
    validate_with_limits(xml, Limits::default())
}
/// Apply XML limits before collecting references or evaluating predicates.
pub fn validate_with_limits(xml: &str, limits: Limits) -> Result<Report> {
    let doc = document(xml, limits)?;
    let root = doc.root_element();
    if !root.has_tag_name((D, "digitalCalibrationCertificate")) {
        return Err(Error::Invalid("DCC root"));
    }
    let ix = Index::collect(root);
    let mut path = format!("/Q{{{D}}}digitalCalibrationCertificate[1]");
    let mut rows = Vec::new();
    let mut budget = 32 * 1024 * 1024;
    if root.attribute("schemaVersion") != Some(SCHEMA_VERSION) {
        Findings {
            path: &path,
            rows: &mut rows,
            budget: &mut budget,
        }
        .report("VERSION")
    }
    visit(
        root,
        &ix,
        &mut HashSet::new(),
        &mut path,
        &mut rows,
        &mut budget,
    )?;
    Ok(Report { findings: rows })
}
impl crate::Document<'_> {
    /// Validate the original certificate against the local Schematron profile.
    pub fn validate_schematron(&self) -> Result<Report> {
        validate(self.as_xml())
    }
}
