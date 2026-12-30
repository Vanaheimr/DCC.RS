use vanaheimr_dcc::{DigitalCalibrationCertificate as Certificate, Error, Limits, Real};

const XML: &str = include_str!("data/voltage.xml");

#[test]
fn scalar_wire_and_edit() {
    let doc = Certificate::parse(XML).unwrap();
    assert_eq!(doc.identifier(), "DCC-TEST-2024-0029");
    assert_eq!(doc.as_xml(), XML);
    assert!(!doc.has_signature());
    let measurement = &doc.readings()[0];
    assert_eq!(measurement.value(), "800.00");
    assert_eq!(measurement.unit(), r"\volt");
    let bytes = measurement.to_mcbor().unwrap();
    assert_eq!(
        bytes,
        [0xd9, 0xac, 0xdc, 0x82, 0xc4, 0x82, 0x21, 0x1a, 0, 1, 0x38, 0x80, 5]
    );
    assert_eq!(Real::from_mcbor(&bytes).unwrap().value(), "800.00");
    let replacement = Real::new("9007199254740993.00", r"\milli\volt", None).unwrap();
    let changed = doc.with_reading(0, &replacement).unwrap();
    assert!(changed.contains("Test &amp; Calibration"));
    let parsed = Certificate::parse(&changed).unwrap();
    assert_eq!(parsed.readings()[0].value(), replacement.value());
    assert_eq!(parsed.readings()[0].unit(), replacement.unit());
    assert!(doc.with_reading(1, &replacement).is_err());
    let mut invalid = bytes;
    invalid.push(0);
    assert!(Real::from_mcbor(&invalid).is_err());
}

#[test]
fn namespace_and_document_order() {
    let xml = XML.replace("xmlns:si=", "xmlns:m=").replace("si:", "m:")
        .replace("DCC-TEST-2024-0029", "Δ &amp; Ω")
        .replace("<dcc:quantity>", "<dcc:list><dcc:quantity>")
        .replace("</dcc:quantity>", r"</dcc:quantity><dcc:list><dcc:quantity><m:real><m:value>-0.000</m:value><m:unit>\ampere</m:unit></m:real></dcc:quantity></dcc:list></dcc:list>");
    let doc = Certificate::parse(&xml).unwrap();
    assert_eq!(doc.identifier(), "Δ & Ω");
    assert_eq!(doc.readings().len(), 2);
    assert_eq!(doc.readings()[0].value(), "800.00");
    let zero = &doc.readings()[1];
    assert_eq!(zero.value(), "-0.000");
    assert!(matches!(zero.to_mcbor(), Err(Error::Unsupported(_))));
    assert!(zero.to_xml().contains(">-0.000<"));
}

#[test]
fn standard_and_expanded_uncertainties_are_not_discarded() {
    for mu in [
        "<si:standardMU><si:valueStandardMU>0.010</si:valueStandardMU></si:standardMU>",
        "<si:expandedMU><si:valueExpandedMU>0.010</si:valueExpandedMU><si:coverageFactor>2</si:coverageFactor><si:coverageProbability>0.95</si:coverageProbability><si:distribution>normal</si:distribution><si:degreesOfFreedom>9</si:degreesOfFreedom></si:expandedMU>",
    ] {
        let xml = XML.replace("</si:real>",&format!("<si:measurementUncertaintyUnivariate>{mu}</si:measurementUncertaintyUnivariate></si:real>"));
        let doc = Certificate::parse(&xml).unwrap();
        let reading = Real::from_mcbor(&doc.readings()[0].to_mcbor().unwrap()).unwrap();
        assert!(reading.to_xml().contains(mu));
    }
}

#[test]
fn signed_input_is_read_only() {
    let xml = XML.replace("</dcc:digitalCalibrationCertificate>",r##"<ds:Signature xmlns:ds="http://www.w3.org/2000/09/xmldsig#"/></dcc:digitalCalibrationCertificate>"##);
    let doc = Certificate::parse(&xml).unwrap();
    assert!(doc.has_signature());
    assert_eq!(doc.as_xml(), xml);
    assert!(doc.with_reading(0, &doc.readings()[0]).is_err());
}

#[test]
fn invalid_or_unsupported_documents_are_never_partially_projected() {
    for xml in [
        XML.replace("3.4.0-rc.4","3.4.0"),
        XML.replace("https://ptb.de/si","urn:other"),
        XML.replace("https://ptb.de/dcc","urn:other"),
        XML.replace("800.00","1,5"),
        XML.replace("<si:value>","<si:value>1</si:value><si:value>"),
        XML.replace("<si:real>","<si:real><si:unknown/>"),
        XML.replace("</si:real>","</si:real><si:complex/>"),
        XML.replace("<dcc:digitalCalibrationCertificate","<!DOCTYPE dcc:digitalCalibrationCertificate [<!ENTITY x 'test'>]><dcc:digitalCalibrationCertificate"),
    ] { assert!(Certificate::parse(&xml).is_err()); }
    assert!(Real::new("1", r"\kilo\metre\tothe{2}", None).is_err());
    assert!(Real::new("1</si:value>", r"\volt", None).is_err());
}

#[test]
fn shorthand_decimal_preserves_scale() {
    let real = Real::new("-.500", r"\ampere", None).unwrap();
    assert_eq!(real.value(), "-.500");
    assert_eq!(real.measurement().value().to_string(), "-0.500");
    assert!(Real::new("+.", r"\ampere", None).is_err());
}

#[test]
fn resource_bounds() {
    let defaults = Limits::default();
    assert!(Certificate::parse_with_limits(
        XML,
        Limits {
            bytes: XML.len(),
            ..defaults
        }
    )
    .is_ok());
    for limits in [
        Limits {
            bytes: XML.len() - 1,
            ..defaults
        },
        Limits {
            nodes: 5,
            ..defaults
        },
        Limits {
            readings: 0,
            ..defaults
        },
        Limits {
            depth: 4,
            ..defaults
        },
    ] {
        assert!(Certificate::parse_with_limits(XML, limits).is_err());
    }
}

#[test]
fn negative_zero_uses_the_dcc_map_and_keeps_scale() {
    for scale in 0..=28 {
        let token = if scale == 0 {
            "-0".to_string()
        } else {
            format!("-0.{}", "0".repeat(scale))
        };
        let real = Real::new(&token, r"\volt", None).unwrap();
        assert!(real.is_negative_zero());
        assert!(real.to_mcbor().is_err());
        let bytes = real.to_dcc_mcbor().unwrap();
        assert_eq!(bytes[0], 0xa3);
        let decoded = Real::from_dcc_mcbor(&bytes).unwrap();
        assert_eq!(decoded.value(), token);
        assert_eq!(decoded.to_dcc_mcbor().unwrap(), bytes);
        let positive = Real::new(&token[1..], r"\volt", None).unwrap();
        assert_eq!(
            positive.to_dcc_mcbor().unwrap(),
            positive.to_mcbor().unwrap()
        );
    }
    let bytes = Real::new("-0.00", r"\volt", None)
        .unwrap()
        .to_dcc_mcbor()
        .unwrap();
    for token in ["+0.00", "-0.01", "-00.0", " -0.0", "-0e00"] {
        let mut bad = bytes.clone();
        bad[bytes.len() - 5..].copy_from_slice(token.as_bytes());
        assert!(Real::from_dcc_mcbor(&bad).is_err());
    }
    assert!(Real::new(&format!("-0.{}", "0".repeat(29)), r"\volt", None)
        .unwrap()
        .to_dcc_mcbor()
        .is_err());
}

#[test]
fn signed_reading_keeps_its_uncertainty() {
    let xml = XML.replace("800.00","-0.000").replace("</si:real>","<si:measurementUncertaintyUnivariate><si:standardMU><si:valueStandardMU>0.010</si:valueStandardMU></si:standardMU></si:measurementUncertaintyUnivariate></si:real>");
    let doc = Certificate::parse(&xml).unwrap();
    let real = &doc.readings()[0];
    assert_eq!(
        Real::from_dcc_mcbor(&real.to_dcc_mcbor().unwrap())
            .unwrap()
            .to_xml(),
        real.to_xml()
    );
    assert!(Certificate::parse(&xml.replace("0.010", "-0.000")).is_err());
}
