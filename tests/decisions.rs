use vanaheimr_dcc::{
    decision::{
        matches_statement, Bounds, DecisionRule, Guard, JointRegion, JointRule, Mode, Status,
    },
    mcbor::McborDocument,
    model::{DataEntry, StatementList},
    parse_decimal, Decimal, Document,
};

fn d(s: &str) -> Decimal {
    parse_decimal(s).unwrap()
}
fn limits() -> Bounds {
    Bounds::new(Some(&d("-1")), Some(&d("1"))).unwrap()
}

#[test]
fn expanded_uncertainty_has_one_canonical_encoding() {
    let xml = include_str!("fixtures/certificate.xml").replace(
        "</s:unit>",
        concat!(
            "</s:unit><s:measurementUncertaintyUnivariate><s:expandedMU>",
            "<s:valueExpandedMU>.20</s:valueExpandedMU><s:coverageFactor>2</s:coverageFactor>",
            "<s:coverageProbability>0.95</s:coverageProbability>",
            "</s:expandedMU></s:measurementUncertaintyUnivariate>"
        ),
    );
    let normalized = xml.replace(">.20<", ">0.20<");
    let a = Document::parse(&xml).unwrap();
    let b = Document::parse(&normalized).unwrap();
    let canonical = a.to_canonical_xml().unwrap();
    assert!(canonical.contains("<si:valueExpandedMU>0.20</si:valueExpandedMU>"));
    assert_eq!(canonical, b.to_canonical_xml().unwrap());
    assert_eq!(a.to_mcbor().unwrap(), b.to_mcbor().unwrap());
}

#[test]
fn exact_edges_and_dynamic_guards() {
    use Status::*;
    let r = DecisionRule::new(
        Mode::NonBinary,
        r"\volt",
        limits(),
        Guard::Expanded(d(".50")),
    )
    .unwrap();
    assert_eq!(
        r.convention(),
        r"DCC-Decision/1 nonBinary TL=[-1,1] w=0.5*U unit=\volt"
    );
    for (x, status) in [
        (".79", Pass),
        (".80", ConditionalPass),
        ("-1", ConditionalPass),
        ("-1.20", ConditionalFail),
        ("1.2000000000000000000000000001", Fail),
    ] {
        assert_eq!(r.decide(&d(x), r"\volt", Some(&d(".4"))).unwrap(), status);
    }
    assert!(r.decide(&d("0"), r"\volt", None).is_err());
    assert!(r.decide(&d("0"), r"\volt", Some(&d("3"))).is_err());
    assert!(r.decide(&d("0"), r"\watt", Some(&d(".4"))).is_err());
    assert!(
        DecisionRule::new(Mode::NonBinary, r"\volt", limits(), Guard::Fixed(d("-.1"))).is_err()
    );
    assert!(Bounds::new(None, None).is_err());
}

#[test]
fn singular_support_and_distinct_acceptance() {
    let line = vec![d("1"), d("1")];
    let region =
        JointRegion::ellipsoid(&[d("0"), d("0")], &[line.clone(), line.clone()], &d("1")).unwrap();
    let rule = JointRule::new(
        &[r"\volt", r"\ampere"],
        JointRegion::cartesian(vec![limits(), limits()]).unwrap(),
        Some(region),
    )
    .unwrap();
    assert!(rule.accepts(&line).unwrap());
    assert!(rule.conforms(&[d("1"), d("-1")]).unwrap());
    assert!(!rule.accepts(&[d("1"), d("-1")]).unwrap());
    assert!(rule.accepts(&[]).is_err());
    assert!(JointRegion::ellipsoid(
        &line,
        &[vec![d("1"), d("2")], vec![d("2"), d("1")]],
        &d("1")
    )
    .is_err());
}

#[test]
fn statement_roundtrip_preserves_id_and_shape() {
    let xml =
        include_str!("fixtures/certificate.xml").replace("<quantity ", r#"<quantity id="U" "#);
    let mut body = Document::parse(&xml).unwrap().into_unsigned().unwrap();
    let DataEntry::Quantity(q) = &body.measurement_results.measurement_result[0]
        .results
        .result[0]
        .data
        .entries[1]
    else {
        panic!()
    };
    let rule = DecisionRule::new(Mode::Binary, r"\volt", limits(), Guard::Simple).unwrap();
    assert!(rule.statement(&[q, q]).is_err());
    let expected = rule.statement(&[q]).unwrap();
    assert_eq!(expected.conformity.as_deref(), Some("pass"));
    body.administrative_data.statements = Some(Box::new(StatementList {
        statement: vec![expected.clone()],
    }));
    let binary = body.to_mcbor().unwrap();
    let xml = McborDocument::from_mcbor(&binary)
        .unwrap()
        .to_canonical_xml()
        .unwrap();
    let mut read = Document::parse(&xml)
        .unwrap()
        .into_unsigned()
        .unwrap()
        .administrative_data
        .statements
        .unwrap()
        .statement
        .remove(0);
    assert!(matches_statement(&expected, &read));
    read.conformity_xml_list = read.conformity.take();
    assert!(!matches_statement(&expected, &read));
}
