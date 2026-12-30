use super::exact::Exact;
use super::{
    child, children, fields, is, local, text, tokens, wrong, Element, Findings, Result, D, S,
};
use num_traits::{Signed, Zero};

fn nested<'a>(n: Option<Element<'a>>, path: &[&str]) -> Option<Element<'a>> {
    path.iter().try_fold(n?, |current, k| child(current, S, k))
}
fn number(n: Option<Element<'_>>) -> Result<Option<Exact>> {
    Exact::parse(&n.map(text).unwrap_or_default())
}
pub(super) fn relative(n: Element<'_>, out: &mut Findings<'_>) -> Result<()> {
    let parent = n.parent_element();
    let mut q = parent;
    if is(parent, D, "uncertainty") {
        let coverage = children(n, S)
            .filter(|v| {
                matches!(
                    local(*v).trim_end_matches("XMLList"),
                    "coverageFactor" | "coverageProbability" | "distribution"
                )
            })
            .count();
        if coverage != 0 && coverage != 3 {
            out.report("REL-COVERAGE")
        }
        let grand = parent.and_then(|v| v.parent_element());
        if is(grand, D, "uncertainties") {
            q = grand.and_then(|v| v.parent_element())
        }
    }
    let Some(q) = q.filter(|v| v.has_tag_name((D, "quantity"))) else {
        return Ok(());
    };
    let real = child(q, S, "real");
    let list = child(q, S, "realListXMLList");
    let size = list.map_or(0, |v| fields(v, &["valueXMLList"]).len());
    let single = child(n, D, "relativeUncertaintySingle");
    let legacy = child(n, D, "relativeUncertaintyXmlList");
    let current = child(n, D, "relativeUncertaintyValue");
    let series = nested(legacy, &["valueXMLList"])
        .or_else(|| child(n, D, "relativeUncertaintyValueXMLList"));
    let absolute = nested(real, &["expandedUnc", "uncertainty"]).or_else(|| {
        nested(
            real,
            &[
                "measurementUncertaintyUnivariate",
                "expandedMU",
                "valueExpandedMU",
            ],
        )
    });
    if legacy.is_some()
        && nested(list, &["expandedUncXMLList"]).is_none()
        && nested(
            list,
            &[
                "measurementUncertaintyUnivariateXMLList",
                "expandedMUXMLList",
            ],
        )
        .is_none()
    {
        out.report("REL-LIST-BASE")
    }
    let value = nested(single, &["value"]);
    if value.is_some() && absolute.is_none() {
        out.report("REL-BASE")
    }
    if single.or(current).is_some() && real.is_none() {
        out.report("REL-SCALAR")
    }
    if series.is_some() && list.is_none() {
        out.report("REL-LIST")
    }
    let shift = match nested(single, &["unit"]).map(text).as_deref() {
        Some(r"\one") => Some(0),
        Some(r"\percent") => Some(-2),
        Some(r"\ppm") => Some(-6),
        _ => None,
    };
    if let Some(shift) = shift {
        if let (Some(mut x), Some(mut r), Some(a)) = (
            number(nested(real, &["value"]))?,
            number(value)?,
            number(absolute)?,
        ) {
            x.n = x.n.abs();
            r.exp += shift;
            if x.n.is_zero() || !r.product(&x).compare(&a).is_eq() {
                out.report("REL-RATIO")
            }
        }
    }
    if size > 0 && series.is_some_and(|s| wrong(s, size)) {
        out.report("REL-COUNT")
    }
    if children(n, S).any(|p| {
        matches!(
            local(p),
            "unitRelativeUncertaintyXMLList"
                | "coverageFactorXMLList"
                | "coverageProbabilityXMLList"
                | "distributionXMLList"
        ) && wrong(p, size)
    }) {
        out.report("REL-PARAMETERS")
    }
    for v in [current, value, series].into_iter().flatten() {
        if tokens(&text(v)).any(|s| {
            s.strip_prefix('-').is_some_and(|v| {
                v.trim_start_matches(['0', '.'])
                    .starts_with(['1', '2', '3', '4', '5', '6', '7', '8', '9'])
            })
        }) {
            out.report("REL-SIGN");
            break;
        }
    }
    Ok(())
}

pub(super) fn columns(list: Element<'_>, size: usize, out: &mut Findings<'_>) {
    let mut count = false;
    let mut params = false;
    for n in children(list, S) {
        let containers = match local(n) {
            "measurementUncertaintyUnivariateXMLList" => children(n, S).collect::<Vec<_>>(),
            "expandedUncXMLList" | "coverageIntervalXMLList" => vec![n],
            _ => continue,
        };
        for c in containers {
            for p in children(c, S).filter(|v| wrong(*v, size)) {
                match local(p) {
                    "uncertaintyXMLList"
                    | "standardUncXMLList"
                    | "valueExpandedMUXMLList"
                    | "valueStandardMUXMLList" => count = true,
                    "coverageFactorXMLList"
                    | "coverageProbabilityXMLList"
                    | "distributionXMLList"
                    | "distrParameter1XMLList"
                    | "distrParameter2XMLList"
                    | "degreesOfFreedomXMLList"
                    | "intervalMinXMLList"
                    | "intervalMaxXMLList" => params = true,
                    _ => {}
                }
            }
        }
    }
    if count {
        out.report("MU-COUNT")
    }
    if params {
        out.report("MU-PARAMETERS")
    }
}

pub(super) fn coverage(n: Element<'_>, out: &mut Findings<'_>) -> Result<()> {
    let readings = match n.ancestors().find(|v| {
        v.tag_name().namespace() == Some(S)
            && matches!(local(*v), "real" | "realList" | "realListXMLList")
    }) {
        Some(owner) if local(owner) == "realList" => children(owner, S)
            .filter(|v| local(*v) == "real")
            .flat_map(|v| fields(v, &["value"]))
            .collect(),
        Some(owner) => fields(owner, &["value", "valueXMLList"]),
        None => Vec::new(),
    };
    let lo = fields(n, &["intervalMin", "intervalMinXMLList"]);
    let hi = fields(n, &["intervalMax", "intervalMaxXMLList"]);
    let size = readings.len().max(1);
    if [lo.len(), hi.len()]
        .iter()
        .any(|&count| count != 1 && count != size)
    {
        return Ok(());
    }
    let mut reversed = false;
    let mut outside = false;
    for i in 0..size {
        let (Some(a), Some(b)) = (
            Exact::parse(&lo[i % lo.len()])?,
            Exact::parse(&hi[i % hi.len()])?,
        ) else {
            continue;
        };
        if a.compare(&b).is_gt() {
            reversed = true
        } else if let Some(v) = readings.get(i) {
            if let Some(x) = Exact::parse(v)? {
                outside |= x.compare(&a).is_lt() || x.compare(&b).is_gt();
            }
        }
    }
    if reversed {
        out.report("MU-ORDER")
    }
    if outside {
        out.report("MU-OUTSIDE")
    }
    Ok(())
}
