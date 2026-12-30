use super::exact::{psd, Cell, Exact};
use super::{
    child, children, fields, has, is, local, text, tokens, uncertainty, wrong, Element, Findings,
    HashSet, Index, Result, S,
};
use crate::{gum::MAX_DIMENSION, reading::parse_unit, Error};
use num_traits::Signed;

fn range(n: Element<'_>, out: &mut Findings<'_>) -> Result<()> {
    let suffix = if local(n) == "realInterval" {
        ""
    } else {
        "XMLList"
    };
    let lower = format!("valueLowerBoundExcluded{suffix}");
    let upper = format!("valueUpperBoundExcluded{suffix}");
    let lo = fields(n, &[&lower, &format!("valueLowerBoundIncluded{suffix}")]);
    let hi = fields(n, &[&upper, &format!("valueUpperBoundIncluded{suffix}")]);
    if lo.is_empty() || lo.len() != hi.len() {
        out.report("RANGE-COUNT")
    } else {
        let mut reversed = false;
        let mut equal = false;
        for (x, y) in lo.iter().zip(hi) {
            if let (Some(a), Some(b)) = (Exact::parse(x)?, Exact::parse(&y)?) {
                let order = a.compare(&b);
                reversed |= order.is_gt();
                equal |= order.is_eq();
            }
        }
        if reversed {
            out.report("RANGE-ORDER")
        }
        if equal && (has(n, S, &lower) || has(n, S, &upper)) {
            out.report("RANGE-EMPTY")
        }
    }
    if child(n, S, "unitXMLList").is_some_and(|v| wrong(v, lo.len())) {
        out.report("RANGE-UNITS")
    }
    Ok(())
}
fn series(n: Element<'_>, out: &mut Findings<'_>) {
    let size = fields(
        n,
        &["valueXMLList", "valueRealXMLList", "valueMagnitudeXMLList"],
    )
    .len();
    if children(n, S).any(|v| {
        matches!(
            local(v),
            "labelXMLList"
                | "significantDigitXMLList"
                | "dateTimeXMLList"
                | "unitPidSIDFXMLList"
                | "unitPidQUDTXMLList"
                | "quantityTypeSIDFXMLList"
                | "quantityTypeQUDTXMLList"
        ) && wrong(v, size)
    }) {
        out.report("SERIES-METADATA")
    }
    let ids = fields(n, &["uniqueIDXMLList"]);
    if has(n, S, "uniqueIDXMLList")
        && (ids.len() != size || ids.iter().collect::<HashSet<_>>().len() != size)
    {
        out.report("SERIES-IDS")
    }
    if local(n) == "complexListXMLList" {
        if size == 0 || fields(n, &["valueImagXMLList", "valuePhaseXMLList"]).len() != size {
            out.report("COMPLEX-COUNT")
        }
        if children(n, S)
            .any(|v| matches!(local(v), "unitXMLList" | "unitPhaseXMLList") && wrong(v, size))
        {
            out.report("COMPLEX-UNITS")
        }
    } else {
        uncertainty::columns(n, size, out)
    }
}
fn matrix(n: Element<'_>, out: &mut Findings<'_>) -> Result<()> {
    let mut cols = Vec::new();
    for column in children(n, S) {
        if cols.len() >= MAX_DIMENSION {
            return Err(Error::Limit("matrix dimension"));
        }
        let mut cells = Vec::new();
        for chunk in children(column, S) {
            let vals = fields(chunk, &["value", "valueXMLList"]);
            if cells.len() + vals.len() > MAX_DIMENSION {
                return Err(Error::Limit("matrix dimension"));
            }
            let units = fields(chunk, &["unit", "unitXMLList"]);
            for (i, v) in vals.iter().enumerate() {
                cells.push(Cell {
                    value: Exact::parse(v)?,
                    unit: units.get(if units.len() == 1 { 0 } else { i }).cloned(),
                });
            }
        }
        cols.push(cells);
    }
    let size = cols.len();
    let owner = n.ancestors().find(|v| {
        v.tag_name().namespace() == Some(S)
            && matches!(local(*v), "complex" | "realList" | "realListXMLList")
    });
    let dimension = owner.map_or(size, |v| match local(v) {
        "complex" => 2,
        "realList" => children(v, S).filter(|r| local(*r) == "real").count(),
        _ => fields(v, &["valueXMLList"]).len(),
    });
    if dimension != size {
        out.report("COV-DIMENSION")
    }
    if size == 0 || cols.iter().any(|c| c.len() != size) {
        out.report("COV-SQUARE");
        return Ok(());
    }
    let mut diagonal = false;
    let mut bound = false;
    let mut asymmetric = false;
    for (i, col) in cols.iter().enumerate() {
        let a = &col[i];
        diagonal |= a.value.as_ref().is_some_and(|v| v.n.is_negative());
        for (j, cell) in col.iter().enumerate() {
            let Some(v) = &cell.value else { continue };
            let mirror = &cols[j][i];
            if j < i
                && cell.unit == mirror.unit
                && mirror.value.as_ref().is_some_and(|w| !v.compare(w).is_eq())
            {
                asymmetric = true
            }
            let b = &cols[j][j];
            if i == j || a.unit != cell.unit || b.unit != cell.unit {
                continue;
            }
            if let (Some(x), Some(y)) = (&a.value, &b.value) {
                if !x.n.is_negative()
                    && !y.n.is_negative()
                    && v.product(v).compare(&x.product(y)).is_gt()
                {
                    bound = true
                }
            }
        }
    }
    if diagonal {
        out.report("COV-DIAGONAL")
    }
    if bound {
        out.report("COV-BOUND")
    }
    if asymmetric {
        out.report("COV-SYMMETRY")
    }
    if !(diagonal || bound || asymmetric) {
        match psd(&cols) {
            Some(false) => out.report("COV-PSD"),
            None => out.report("COV-PSD-UNKNOWN"),
            _ => {}
        }
    }
    Ok(())
}
fn hybrid(n: Element<'_>, out: &mut Findings<'_>) -> Result<()> {
    let items = children(n, S)
        .filter(|v| matches!(local(*v), "real" | "constant"))
        .collect::<Vec<_>>();
    if items.is_empty() {
        let sizes = children(n, S)
            .filter(|v| matches!(local(*v), "realList" | "realListXMLList"))
            .map(|v| {
                children(v, S).filter(|c| local(*c) == "real").count()
                    + fields(v, &["valueXMLList"]).len()
            })
            .collect::<HashSet<_>>();
        if sizes.len() > 1 {
            out.report("HYBRID-COUNT")
        }
        return Ok(());
    }
    let mut units = HashSet::new();
    let mut dimensions = HashSet::new();
    let mut values = Vec::new();
    for item in &items {
        let Some(unit) = child(*item, S, "unit").map(text) else {
            continue;
        };
        if let Ok((_, prefix)) = parse_unit(&unit) {
            let base = unit.rsplit('\\').next().unwrap_or("");
            if matches!(
                base,
                "volt"
                    | "ampere"
                    | "watt"
                    | "ohm"
                    | "metre"
                    | "second"
                    | "hertz"
                    | "gram"
                    | "kelvin"
                    | "pascal"
                    | "joule"
                    | "newton"
            ) {
                dimensions.insert(base.to_owned());
                if let Some(s) = fields(*item, &["value"]).first() {
                    if let Some(mut value) = Exact::parse(s)? {
                        value.exp += prefix.exponent();
                        values.push(value);
                    }
                }
            }
        }
        units.insert(unit);
    }
    if !units.iter().any(|u| u.starts_with('\\')) {
        out.report("HYBRID-SI")
    }
    if units.len() != items.len() {
        out.report("HYBRID-UNITS")
    }
    if dimensions.len() > 1 {
        out.report("HYBRID-DIMENSION")
    } else if values.windows(2).any(|p| !p[0].compare(&p[1]).is_eq()) {
        out.report("HYBRID-VALUE")
    }
    Ok(())
}
fn links(n: Element<'_>, ix: &Index, out: &mut Findings<'_>) {
    let dep = local(n) == "dependenciesMU";
    let (code, id, value) = if dep {
        ("DEP", "inputQuantityID", "valueContributionMU")
    } else {
        ("CORR", "correlatedQuantityID", "valueCorrelation")
    };
    let ids = fields(n, &[id]);
    let unique = ids.iter().collect::<HashSet<_>>();
    if ids.is_empty() || ids.len() != fields(n, &[value]).len() {
        out.report(&format!("{code}-COUNT"))
    }
    if ids.len() != unique.len() {
        out.report(&format!("{code}-DUPLICATE"))
    }
    if ids.iter().any(|v| !ix.identifiers.contains(v)) {
        out.report(&format!("{code}-EXTERNAL"))
    }
    if dep
        && n.ancestors()
            .find(|v| v.has_tag_name((S, "real")))
            .is_some_and(|a| fields(a, &["uniqueID"]).iter().any(|v| unique.contains(v)))
    {
        out.report("DEP-SELF")
    }
}
pub(super) fn evaluate(n: Element<'_>, ix: &Index, out: &mut Findings<'_>) -> Result<()> {
    let parent = n.parent_element();
    match local(n) {
        "realInterval" | "realIntervalXMLList" => range(n, out)?,
        "coverageInterval"
        | "coverageIntervalMU"
        | "coverageIntervalXMLList"
        | "coverageIntervalMUXMLList" => uncertainty::coverage(n, out)?,
        "real" | "complex" if is(parent, S, &format!("{}List", local(n))) => {
            let p = parent.unwrap();
            if has(n, S, "unit") == has(p, S, "listUnit") {
                out.report("LIST-UNIT")
            }
            if has(n, S, "valuePhase") && has(n, S, "unitPhase") == has(p, S, "listUnitPhase") {
                out.report("LIST-PHASE")
            }
        }
        "complexListXMLList" | "realListXMLList" => series(n, out),
        "uniqueIDXMLList" if is(parent, S, "complex") => {
            let value = text(n);
            let ids = tokens(&value).collect::<Vec<_>>();
            if ids.len() != 2 || ids[0] == ids[1] {
                out.report("COMPLEX-IDS")
            }
        }
        "valueMagnitude" | "valueMagnitudeXMLList" => {
            for v in tokens(&text(n)) {
                if Exact::parse(v)?.is_some_and(|x| x.n.is_negative()) {
                    out.report("POLAR-SIGN");
                    break;
                }
            }
        }
        "dependenciesMU" | "correlations" => links(n, ix, out),
        "covarianceMatrix" | "covarianceMatrixXMLList" => matrix(n, out)?,
        "ellipsoidalRegionMUXMLList" | "rectangularRegionMUXMLList"
            if is(parent, S, "measurementUncertaintyMultivariateXMLList") =>
        {
            if children(n, S)
                .any(|v| local(v) != "covarianceMatrixXMLList" && tokens(&text(v)).count() != 1)
            {
                out.report("REGION-PARAMETERS")
            }
        }
        "hybrid" => hybrid(n, out)?,
        "unit" if is(parent, S, "real") => {
            let unit = text(n);
            if unit.is_empty() || unit.contains([' ', '\n', '\r', '\t']) {
                out.report("UNIT-SCALAR")
            }
            if is(parent.and_then(|p| p.parent_element()), S, "hybrid")
                && unit.starts_with('|')
                && !ix.units.contains(&unit)
            {
                out.report("UNIT-UNDECLARED")
            }
        }
        "unitXMLList" => {
            if let Some(vals) = parent.and_then(|p| child(p, S, "valueXMLList")) {
                let unit = text(n);
                let units = tokens(&unit).collect::<Vec<_>>();
                if units.len() != 1 && units.len() != tokens(&text(vals)).count() {
                    out.report("UNIT-COUNT")
                }
                if units.len() > 1 && units.iter().all(|u| *u == units[0]) {
                    out.report("UNIT-REPEATED")
                }
            }
        }
        _ => {}
    }
    Ok(())
}
