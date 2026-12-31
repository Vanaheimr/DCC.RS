use vanaheimr_dcc::{
    signatures::{
        assessment::{assess_cose, assess_xml, Integrity, Validation},
        cose, xml, Options, Policy, SigningKey, Trust,
    },
    Document, Limits,
};

const INPUT: &str = include_str!("fixtures/verified.xml");

#[test]
fn empty_pins_never_fall_back_and_partial_validation_never_accepts() {
    let signer = SigningKey::generate("p256".parse().unwrap()).unwrap();
    let xml = xml::sign(INPUT, &signer, false).unwrap();
    let validation = Validation::default();
    let bad = xml::sign(include_str!("fixtures/certificate.xml"), &signer, false).unwrap();
    let empty = assess_xml(&xml, Options::default(), validation).unwrap();
    assert_eq!(empty.integrity, Integrity::NotChecked);
    assert_eq!(empty.policy, None);
    assert!(!empty.authenticated && !empty.accepted());
    let pins = [signer.verification_key().clone()];
    let options = Options {
        trust: Trust::Pinned(&pins),
        ..Default::default()
    };
    let rejected = assess_xml(&bad, options, validation).unwrap();
    assert!(rejected.authenticated && !rejected.accepted());
    assert_eq!(rejected.domain_validity(), Some(false));
    let full = assess_xml(&xml, options, validation).unwrap();
    assert!(full.accepted(), "{full:?}");
    assert_eq!(full.signers[0].key_index, Some(0));
    let partial = assess_xml(
        &xml,
        options,
        Validation {
            schema: true,
            schematron: false,
        },
    )
    .unwrap();
    assert!(partial.authenticated && partial.all_valid() && !partial.accepted());
    assert_eq!(partial.domain_validity(), None);
    let family = assess_xml(
        &xml,
        Options {
            policy: Policy::Hybrid,
            ..options
        },
        validation,
    )
    .unwrap();
    assert_eq!(family.policy, Some(false));
    assert!(family.authenticated && !family.all_valid() && !family.accepted());
    assert_eq!(
        assess_xml("<", options, validation).unwrap().integrity,
        Integrity::NotChecked
    );
    assert_eq!(
        assess_xml(INPUT, options, validation).unwrap().integrity,
        Integrity::Unsigned
    );
}

#[test]
fn attempts_accumulate_in_wire_order_and_abort_before_acceptance() {
    let a = SigningKey::generate("p256".parse().unwrap()).unwrap();
    let b = SigningKey::generate("p256".parse().unwrap()).unwrap();
    let xml = xml::sign(&xml::sign(INPUT, &a, true).unwrap(), &b, true).unwrap();
    let bytes = Document::parse(INPUT).unwrap().to_mcbor().unwrap();
    let first = cose::sign(&bytes, &a, Default::default()).unwrap();
    let both = cose::append(&first, &b, Default::default()).unwrap();
    let pins = [b.verification_key().clone(), a.verification_key().clone()];
    for max_attempts in [2, 3, 4] {
        let options = Options {
            trust: Trust::Pinned(&pins),
            max_attempts,
            ..Default::default()
        };
        for result in [
            assess_xml(&xml, options, Validation::default()),
            assess_cose(&both, &[], options, Validation::default()),
        ] {
            if max_attempts == 2 {
                assert_eq!(
                    result.unwrap_err().limit_code(),
                    Some("ERR_SIGNATURE_LIMIT_EXCEEDED")
                );
            } else {
                let report = result.unwrap();
                assert!(report.accepted());
                assert_eq!(
                    report
                        .signers
                        .iter()
                        .map(|s| s.key_index)
                        .collect::<Vec<_>>(),
                    [Some(1), Some(0)]
                );
            }
        }
    }
}

#[test]
fn wire_limits_include_declarations_and_exclude_inherited_namespaces() {
    let input = r#"<q xmlns="urn:a" xmlns:b="urn:b"><b:x a="1" b="2">🧪</b:x></q>"#;
    let limits = Limits {
        attributes: 2,
        input_length: input.encode_utf16().count(),
        elements: 2,
        depth: 2,
        ..Default::default()
    };
    let check = |l| {
        vanaheimr_dcc::schematron::validate_with_limits(input, l)
            .unwrap_err()
            .limit_code()
    };
    // The test fragment is not a DCC. A root error must not be a budget failure.
    assert_eq!(check(limits), None);
    for small in [
        Limits {
            attributes: 1,
            ..limits
        },
        Limits {
            elements: 1,
            ..limits
        },
        Limits {
            input_length: limits.input_length - 1,
            ..limits
        },
    ] {
        assert_eq!(check(small), Some("ERR_XML_LIMIT_EXCEEDED"));
    }
}
