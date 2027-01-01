use vanaheimr_dcc::{
    mcbor::{McborDocument, Options},
    Certificate, Document, Error, Limits,
};

const INPUT: &str = include_str!("fixtures/certificate.xml");

#[test]
fn prepared_schema_keeps_document_state_local() {
    let bad = INPUT.replace("2024-02-29", "2024-02-30");
    let worker = || {
        for _ in 0..3 {
            assert!(matches!(Document::parse(&bad), Err(Error::Schema(_))));
            let doc = Document::parse(INPUT).unwrap();
            let canonical = doc.to_canonical_xml().unwrap();
            let reparsed = Document::parse(&canonical).unwrap();
            assert_eq!(reparsed.to_canonical_xml().unwrap(), canonical);
            let wire = reparsed.to_mcbor().unwrap();
            let mut altered = wire.clone();
            let index = altered
                .windows(10)
                .position(|w| w == b"2024-02-29")
                .unwrap();
            altered[index + 8..index + 10].copy_from_slice(b"30");
            assert!(matches!(
                McborDocument::from_mcbor(&altered),
                Err(Error::Schema(_))
            ));
            let good = McborDocument::from_mcbor(&wire).unwrap();
            assert_eq!(good.to_canonical_xml().unwrap(), canonical);
            assert_eq!(good.to_mcbor().unwrap(), wire);
        }
    };
    std::thread::scope(|scope| {
        scope.spawn(worker);
        worker();
    });
}

#[test]
fn canonical_source_still_obeys_tighter_limits_and_drafts_are_revalidated() {
    let canonical = Document::parse(INPUT).unwrap().to_canonical_xml().unwrap();
    let doc = Document::parse(&canonical).unwrap();
    let mut options = Options::default();
    options.xml.elements = 1;
    assert!(matches!(
        doc.to_mcbor_with_options(options),
        Err(Error::Limit(_))
    ));
    let bytes = doc.to_mcbor().unwrap();
    assert!(matches!(
        McborDocument::from_mcbor_with_options(&bytes, options),
        Err(Error::Limit(_))
    ));
    let mut draft = Certificate::from_mcbor(&bytes).unwrap();
    draft.administrative_data.core_data.begin_performance_date = "2024-02-30".into();
    assert!(draft.to_canonical_xml().is_err());
    assert!(draft.to_mcbor().is_err());
}

#[test]
fn shared_uncertainty_stays_compact_until_a_parameter_varies_by_reading() {
    let source = INPUT.replace(
        r"<s:real><s:value>-0.000</s:value><s:unit>\volt</s:unit></s:real>",
        r"<s:realListXMLList><s:valueXMLList>1 2 3</s:valueXMLList><s:unitXMLList>\volt</s:unitXMLList>
        <s:expandedUncXMLList><s:uncertaintyXMLList>0.3000</s:uncertaintyXMLList>
        <s:coverageFactorXMLList>2.0</s:coverageFactorXMLList>
        <s:coverageProbabilityXMLList>NaN</s:coverageProbabilityXMLList>
        <s:distributionXMLList>normal</s:distributionXMLList></s:expandedUncXMLList></s:realListXMLList>",
    );
    for (distribution, expected) in [
        ("normal", "0.3000"),
        ("normal rectangular normal", "0.3000 0.3000 0.3000"),
    ] {
        let input = source.replace("normal", distribution);
        let doc = Document::parse(&input).unwrap();
        let xml = doc.to_canonical_xml().unwrap();
        assert!(xml.contains(&format!(
            "<si:uncertaintyXMLList>{expected}</si:uncertaintyXMLList>"
        )));
        let wire = doc.to_mcbor().unwrap();
        let decoded = McborDocument::from_mcbor(&wire).unwrap();
        assert_eq!(decoded.to_canonical_xml().unwrap(), xml);
        assert_eq!(decoded.to_mcbor().unwrap(), wire);
    }
}

#[test]
fn editable_body_and_auto_detection() {
    let source = Document::parse(INPUT).unwrap();
    let wire = source.to_mcbor().unwrap();
    assert!(wire.starts_with(&[0xd9, 0xd9, 0xf7]));
    let xml = source.to_canonical_xml().unwrap();
    for input in [wire.as_slice(), INPUT.as_bytes()] {
        let doc = McborDocument::parse_auto(input).unwrap();
        assert_eq!(doc.to_canonical_xml().unwrap(), xml);
        assert_eq!(doc.to_mcbor().unwrap(), wire);
        assert!(doc.signatures().is_empty());
    }
    let mut draft = Certificate::from_mcbor(&wire).unwrap();
    draft.administrative_data.core_data.unique_identifier = "Δ<&>".into();
    let edited = draft.to_mcbor().unwrap();
    assert_ne!(wire, edited);
    let doc = Certificate::from_mcbor(&edited).unwrap();
    assert_eq!(doc.administrative_data.core_data.unique_identifier, "Δ<&>");
    assert_eq!(doc.to_mcbor().unwrap(), edited);
}

#[test]
fn extension_nodes_and_exact_numbers() {
    let mixed = INPUT.replace("left", "left &amp; <![CDATA[<&>]]>right<!--ok-->");
    for (number, canonical, unit) in [
        ("-0.000", "-0.000", r"\volt"),
        (
            "-18446744073709551617.0000",
            "-18446744073709551617.0000",
            r"\metre\second\tothe{-1}",
        ),
        ("0.00", "0.00", r"\kilogram\metre\tothe{-3}"),
        ("1.20E+3", "120e1", r"\volt"),
        ("1.20E-3", "0.00120", r"\kilo\watt\hour"),
        ("2.000", "2.000", r"\metre\tothe{1/2}"),
        ("800.00", "800.00", r"\metre\tothe{2}"),
    ] {
        let xml = mixed.replace("-0.000", number).replace(r"\volt", unit);
        let source = Document::parse(&xml).unwrap();
        let data = source.to_mcbor().unwrap();
        let decoded = McborDocument::from_mcbor(&data).unwrap();
        assert_eq!(decoded.to_mcbor().unwrap(), data);
        let restored = decoded.to_canonical_xml().unwrap();
        assert!(restored.contains(&format!(
            "<si:value>{canonical}</si:value><si:unit>{unit}</si:unit>"
        )));
        assert!(restored.contains("left &amp; <![CDATA[<&>]]>right<!--ok-->"));
    }
}

#[test]
fn reject_alternate_encodings_and_limits() {
    let source = Document::parse(INPUT).unwrap();
    let data = source.to_mcbor().unwrap();
    let mut trailing = data.clone();
    trailing.push(0);
    let nonminimal = [&[0xda, 0, 0, 0xd9, 0xf7][..], &data[3..]].concat();
    for invalid in [
        &data[3..],
        &data[..data.len() - 1],
        &trailing,
        &nonminimal,
        &[0xd8, 98, 0x80],
    ] {
        assert!(McborDocument::from_mcbor(invalid).is_err());
    }
    let mut options = Options::default();
    options.cbor.max_input_bytes = Some(data.len());
    assert!(McborDocument::from_mcbor_with_options(&data, options).is_ok());
    options.cbor.max_input_bytes = Some(data.len() - 1);
    let small = Options {
        xml: Limits {
            bytes: 128,
            ..Default::default()
        },
        ..Default::default()
    };
    for limits in [options, small] {
        assert!(McborDocument::from_mcbor_with_options(&data, limits).is_err());
        assert!(source.to_mcbor_with_options(limits).is_err());
    }
}

#[test]
fn reject_unknown_fields_and_malformed_signature_blocks() {
    use metrological_cbor::{decode_with_options, encode, CborValue as V, DecodeLimits};
    let bytes = Document::parse(INPUT).unwrap().to_mcbor().unwrap();
    let root = decode_with_options(&bytes, &DecodeLimits::default(), true).unwrap();
    assert_eq!(encode(&root).unwrap(), bytes);
    for (key, value) in [
        ("unexpected", V::Int(1.into())),
        ("xmlSignatures", V::Array(vec![])),
        (
            "xmlSignatures",
            V::Array(vec![V::Text("<ds:Signature/><ds:Signature/>".into())]),
        ),
        (
            "xmlSignatures",
            V::Array(vec![V::Text("<Signature xmlns=\"urn:other\"/>".into())]),
        ),
    ] {
        let mut candidate = root.clone();
        let V::Tag(_, body) = &mut candidate else {
            unreachable!()
        };
        let V::Map(entries) = body.as_mut() else {
            unreachable!()
        };
        entries.push((V::Text(key.into()), value));
        let changed = encode(&candidate).unwrap();
        assert!(McborDocument::from_mcbor(&changed).is_err());
    }
}

#[test]
fn transport_signatures_without_authorizing_edits() {
    let canonical = Document::parse(INPUT).unwrap().to_canonical_xml().unwrap();
    let sig = r#"<Signature xmlns="http://www.w3.org/2000/09/xmldsig#"><SignedInfo><CanonicalizationMethod Algorithm="urn:c"/><SignatureMethod Algorithm="urn:s"/><Reference><DigestMethod Algorithm="urn:d"/><DigestValue>AA==</DigestValue></Reference></SignedInfo><SignatureValue>AA==</SignatureValue></Signature>"#;
    let end = "</dcc:digitalCalibrationCertificate>";
    let signed = canonical.replace(end, &format!("{sig}{sig}{end}"));
    let source = Document::parse(&signed).unwrap();
    let bytes = source.to_mcbor().unwrap();
    let dotnet = signed.replacen("UTF-8", "utf-8", 1);
    let original = Document::parse(&dotnet).unwrap();
    assert_eq!(original.as_xml(), dotnet);
    assert_eq!(original.to_canonical_xml().unwrap(), signed);
    assert_eq!(original.to_mcbor().unwrap(), bytes);
    let decoded = McborDocument::from_mcbor(&bytes).unwrap();
    assert_eq!(decoded.signatures(), &[sig, sig]);
    assert_eq!(decoded.to_canonical_xml().unwrap(), signed);
    assert_eq!(decoded.to_mcbor().unwrap(), bytes);
    assert!(matches!(
        decoded.into_unsigned(),
        Err(Error::Unsupported(_))
    ));
    assert!(Certificate::from_mcbor(&bytes).is_err());
    let limits = Options {
        signatures: 1,
        ..Default::default()
    };
    assert!(source.to_mcbor_with_options(limits).is_err());
    assert!(McborDocument::from_mcbor_with_options(&bytes, limits).is_err());
    let spaced = signed.replace(end, &format!("\n{end}"));
    assert!(Document::parse(&spaced).unwrap().to_mcbor().is_err());
}
