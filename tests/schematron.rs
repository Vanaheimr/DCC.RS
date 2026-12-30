use vanaheimr_dcc::{
    schematron::{validate, validate_with_limits, Role},
    Document, Error, Limits,
};
const XML: &str = include_str!("fixtures/certificate.xml");

fn certificate(content: &str) -> String {
    format!(
        r#"<digitalCalibrationCertificate xmlns="https://ptb.de/dcc" xmlns:s="https://ptb.de/si" schemaVersion="3.4.0-rc.4">{content}</digitalCalibrationCertificate>"#
    )
}

#[test]
fn original_and_model_and_version() {
    let doc = Document::parse(XML).unwrap();
    assert_eq!(
        doc.validate_schematron().unwrap().findings,
        validate(XML).unwrap().findings
    );
    let report = validate(&certificate("").replace("3.4.0-rc.4", "3.4.0")).unwrap();
    assert!(!report.is_valid());
    let f = &report.findings[0];
    assert_eq!(
        (f.id, f.role, f.message),
        (
            "VERSION",
            Role::Error,
            "This profile expects DCC 3.4.0-rc.4."
        )
    );
    assert_eq!(
        f.location,
        "/Q{https://ptb.de/dcc}digitalCalibrationCertificate[1]"
    );
}

#[test]
fn repeated_reference_errors_keep_attribute_paths() {
    let xml = certificate(r#"<item refId="bad"/><item refId="bad"/>"#);
    let report = validate(&xml).unwrap();
    let paths: Vec<_> = report
        .findings
        .iter()
        .filter(|f| f.id == "REF-UNKNOWN")
        .map(|f| f.location.as_str())
        .collect();
    assert_eq!(paths.len(), 2);
    assert!(paths[0].ends_with("/Q{https://ptb.de/dcc}item[1]/@Q{}refId"));
    assert!(paths[1].ends_with("/Q{https://ptb.de/dcc}item[2]/@Q{}refId"));
}

#[test]
fn exact_interval_order_and_resource_limits() {
    let xml=certificate("<s:realInterval><s:valueLowerBoundIncluded>1.0000000000000000000000000000001e999999999999</s:valueLowerBoundIncluded><s:valueUpperBoundIncluded>1e999999999999</s:valueUpperBoundIncluded></s:realInterval>");
    assert!(validate(&xml)
        .unwrap()
        .findings
        .iter()
        .any(|f| f.id == "RANGE-ORDER"));
    assert!(matches!(
        validate_with_limits(
            &xml,
            Limits {
                depth: 2,
                ..Default::default()
            }
        ),
        Err(Error::Limit(_))
    ));
    assert!(validate(&format!("<!DOCTYPE x>{xml}")).is_err());
    assert!(validate("<other/>").is_err());
}

#[test]
fn pairwise_bounds_do_not_prove_psd() {
    let column = |values: &str| {
        format!(
            r#"<s:column><s:realListXMLList><s:valueXMLList>{values}</s:valueXMLList><s:unitXMLList>\one</s:unitXMLList></s:realListXMLList></s:column>"#
        )
    };
    let xml = certificate(&format!(
        "<s:covarianceMatrixXMLList>{}{}{}</s:covarianceMatrixXMLList>",
        column("1 .9 .9"),
        column(".9 1 -.9"),
        column(".9 -.9 1")
    ));
    let has = |xml: &str, code: &str| validate(xml).unwrap().findings.iter().any(|f| f.id == code);
    assert!(has(&xml, "COV-PSD"));
    assert!(!has(&xml.replace("-.9", ".9"), "COV-PSD"));
    assert!(has(&xml.replacen(r"\one", r"\volt", 1), "COV-PSD-UNKNOWN"));
}
