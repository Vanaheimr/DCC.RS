use vanaheimr_dcc::{
    dsi::Quantity,
    model::{DataEntry, Document, Extension, SiContent},
    schema, Error, Limits,
};

const INPUT: &str = include_str!("fixtures/certificate.xml");

#[test]
fn create_a_new_certificate_from_owned_rings() {
    let body = Document::parse(INPUT).unwrap().into_unsigned().unwrap();
    let draft = vanaheimr_dcc::Certificate::new(body.administrative_data, body.measurement_results);
    let xml = draft.to_canonical_xml().unwrap();
    let certificate = Document::parse(&xml).unwrap();
    assert_eq!(certificate.body(), &draft);
    assert!(!xml.contains("schemaLocation"));
    assert!(certificate.body().comment.is_none() && certificate.body().document.is_none());
}

#[test]
fn reject_incompatible_dsi_fields() {
    let mut body = Document::parse(INPUT).unwrap().into_unsigned().unwrap();
    let data = &mut body.measurement_results.measurement_result[0]
        .results
        .result[0]
        .data;
    let DataEntry::Quantity(q) = &mut data.entries[1] else {
        unreachable!()
    };
    q.constant = q.real.take();
    assert!(matches!(
        body.to_canonical_xml(),
        Err(Error::Invalid("D-SI field type"))
    ));
}

#[test]
fn edit_all_rings_and_revalidate() {
    let source = Document::parse(INPUT).unwrap();
    assert_eq!(source.as_xml(), INPUT);
    let mut model = source.into_unsigned().unwrap();
    let core = &mut model.administrative_data.core_data;
    assert_eq!(core.unique_identifier, "R&D-1");
    core.unique_identifier = "Δ<&>".into();
    model.report_title.as_mut().unwrap().content[1].value = "New title".into();
    let entries = &mut model.measurement_results.measurement_result[0]
        .results
        .result[0]
        .data
        .entries;
    assert!(matches!(
        entries.as_slice(),
        [
            DataEntry::Text(_),
            DataEntry::Quantity(_),
            DataEntry::Text(_)
        ]
    ));
    let DataEntry::Quantity(q) = &mut entries[1] else {
        unreachable!()
    };
    assert_eq!(q.ref_id.as_deref(), Some("meter"));
    assert!(q
        .real
        .as_ref()
        .unwrap()
        .quantity()
        .unwrap()
        .to_xml()
        .contains("-0.000"));
    let new=Quantity::parse(r#"<si:real xmlns:si="https://ptb.de/si"><si:value>9007199254740993.000</si:value><si:unit>\volt</si:unit></si:real>"#).unwrap();
    q.real = Some(Box::new(SiContent::from_quantity(&new).unwrap()));
    model
        .comment
        .as_mut()
        .unwrap()
        .extensions
        .push(Extension::parse(r#"<extra xmlns="urn:extra"><child xmlns=""/></extra>"#).unwrap());
    model.document.as_mut().unwrap().file_name = "test.txt".into();
    let xml = model.to_canonical_xml().unwrap();
    assert!(xml.contains("Δ&lt;&amp;&gt;"));
    assert!(xml.contains("left<lab:point/>right"));
    assert!(xml.contains("9007199254740993.000"));
    assert!(xml.contains(r#"<child xmlns=""/>"#));
    assert!(xml.find("<dcc:dccSoftware>").unwrap() < xml.find("<dcc:customer>").unwrap());
    let restored = Document::parse(&xml).unwrap();
    assert_eq!(restored.to_canonical_xml().unwrap(), xml);
    assert_eq!(
        restored.body().document.as_ref().unwrap().file_name,
        "test.txt"
    );
    assert_eq!(
        restored
            .body()
            .administrative_data
            .core_data
            .unique_identifier,
        "Δ<&>"
    );
    model.measurement_results.measurement_result.clear();
    assert!(matches!(model.to_canonical_xml(), Err(Error::Schema(_))));
}

#[test]
fn strict_schema_and_diagnostics() {
    schema::validate(INPUT).unwrap();
    for (before, after) in [
        ("2024-02-29", "2023-02-29"),
        ("QUJD", "%%%!"),
        ("QUJD", "AB=="),
        ("-0.000", "1,0"),
        ("DE</country", "X</country"),
        ("https://ptb.de/si", "urn:other"),
        ("<customer>", "<customer forbidden=\"x\">"),
        ("id=\"meter\"", "id=\"42\""),
    ] {
        let xml = INPUT.replace(before, after);
        let err = schema::validate(&xml).unwrap_err();
        assert!(matches!(err, Error::Schema(_)), "{before}: {err}");
        assert!(
            err.to_string().contains("digitalCalibrationCertificate"),
            "{err}"
        );
        assert!(Document::parse(&xml).is_err());
    }
    assert!(schema::validate(&INPUT.replace("3.4.0-rc.4", "3.4.0")).is_err());
    assert!(schema::validate("<real xmlns=\"https://ptb.de/si\"/>").is_err());
}

#[test]
fn limits_and_dtd_precede_schema_processing() {
    for limits in [
        Limits {
            bytes: INPUT.len() - 1,
            ..Limits::default()
        },
        Limits {
            depth: 4,
            ..Limits::default()
        },
        Limits {
            nodes: 10,
            ..Limits::default()
        },
    ] {
        assert!(schema::validate_with_limits(INPUT, limits).is_err());
        assert!(Document::parse_with_limits(INPUT, limits).is_err());
        assert!(Document::parse(INPUT)
            .unwrap()
            .body()
            .to_canonical_xml_with_limits(limits)
            .is_err());
    }
    assert!(schema::validate(&format!("<!DOCTYPE x [<!ENTITY x 'test'>]>{INPUT}")).is_err());
    assert!(Extension::parse("<!DOCTYPE x><x/>").is_err());
}

#[test]
fn signature_is_opaque_and_noncanonical_signed_input_is_read_only() {
    let canonical = Document::parse(INPUT).unwrap().to_canonical_xml().unwrap();
    let sig = r#"<Signature xmlns="http://www.w3.org/2000/09/xmldsig#"><SignedInfo><CanonicalizationMethod Algorithm="urn:c"/><SignatureMethod Algorithm="urn:s"/><Reference><DigestMethod Algorithm="urn:d"/><DigestValue>AA==</DigestValue></Reference></SignedInfo><SignatureValue>AA==</SignatureValue></Signature>"#;
    let end = "</dcc:digitalCalibrationCertificate>";
    let signed = canonical.replace(end, &format!("{sig}{sig}{end}"));
    let doc = Document::parse(&signed).unwrap();
    assert_eq!(doc.signatures(), &[sig, sig]);
    assert_eq!(doc.to_canonical_xml().unwrap(), signed);
    assert!(doc.into_unsigned().is_err());
    let spaced = signed.replace(end, &format!("\n{end}"));
    let doc = Document::parse(&spaced).unwrap();
    assert_eq!(doc.as_xml(), spaced);
    assert!(matches!(doc.to_canonical_xml(), Err(Error::Unsupported(_))));
    assert!(schema::validate(&signed.replace("DigestMethod", "InvalidMethod")).is_err());
}
