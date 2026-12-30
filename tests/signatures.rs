use std::collections::BTreeSet;
use vanaheimr_dcc::{
    signatures::{cose, xml, Algorithm, Options, Policy, SigningKey, Trust, VerificationKey},
    Document, Error, Limits,
};

const INPUT: &str = include_str!("fixtures/certificate.xml");

fn key(id: &str) -> SigningKey {
    SigningKey::generate(id.parse().unwrap()).unwrap()
}
fn embedded() -> Options<'static> {
    Options {
        trust: Trust::Embedded,
        ..Default::default()
    }
}

#[test]
fn profiles_are_unique_and_closed() {
    let profiles = Algorithm::ALL;
    assert_eq!(profiles.len(), 59);
    assert_eq!(
        profiles
            .iter()
            .filter(|a| a.post_quantum() && a.classical())
            .count(),
        18
    );
    assert_eq!(
        profiles
            .iter()
            .map(|a| a.uri())
            .collect::<BTreeSet<_>>()
            .len(),
        profiles.len()
    );
    for &a in profiles {
        assert_eq!(a.name().parse::<Algorithm>().unwrap(), a);
    }
    assert!("unknown".parse::<Algorithm>().is_err());
}

#[test]
fn xml_trust_policy_and_limits() {
    let signer = key("ed25519");
    let pk = signer.verification_key();
    let pins = [VerificationKey::from_spki(pk.algorithm(), pk.spki()).unwrap()];
    assert!(VerificationKey::from_spki("ed448".parse().unwrap(), pk.spki()).is_err());
    let opts = Options {
        trust: Trust::Pinned(&pins),
        ..Default::default()
    };
    assert!(!xml::verify(INPUT, opts).unwrap().valid());
    let signed = xml::sign(INPUT, &signer, false).unwrap();
    assert_eq!(
        xml::reference(INPUT, Limits::default()).unwrap(),
        xml::reference(&signed, Limits::default()).unwrap()
    );
    assert!(!xml::verify(&signed, Options::default()).unwrap().valid());
    let untrusted = xml::verify(&signed, embedded()).unwrap();
    assert!(untrusted.valid() && !untrusted.authenticated);
    let trusted = xml::verify(&signed, opts).unwrap();
    assert!(trusted.valid() && trusted.authenticated);
    let strict = xml::verify(
        &signed,
        Options {
            policy: Policy::Hybrid,
            ..opts
        },
    )
    .unwrap();
    assert!(strict.authenticated && !strict.valid());
    assert!(matches!(
        xml::verify(
            &signed,
            Options {
                max_attempts: 0,
                ..opts
            }
        ),
        Err(Error::Limit(_))
    ));
    assert!(xml::sign(&signed, &signer, true).is_err());
    for changed in [
        signed.replace("Customer", "Other"),
        signed.replace("URI=\"\"", "URI=\"#item\""),
        signed.replace("enveloped-signature", "other"),
    ] {
        assert!(!xml::verify(&changed, opts).is_ok_and(|r| r.valid()));
    }
    assert!(xml::verify(&format!("<?test data?>{signed}"), opts).is_err());
}

#[test]
fn cose_binds_aad_and_orders_signers() {
    let doc = Document::parse(INPUT).unwrap();
    let payload = doc.to_mcbor().unwrap();
    let a = key("ed25519");
    let b = key("p256");
    let pins = [a.verification_key().clone(), b.verification_key().clone()];
    let opts = Options {
        trust: Trust::Pinned(&pins),
        ..Default::default()
    };
    let sign = cose::SignOptions {
        kid: Some(b"lab"),
        aad: b"calibration",
        ..Default::default()
    };
    let raw = cose::sign(&payload, &a, sign).unwrap();
    let both = cose::append(&raw, &b, sign).unwrap();
    let (report, original) = cose::open(&both, sign.aad, opts).unwrap();
    assert_eq!(original, payload);
    assert_eq!(report.signatures.len(), 2);
    assert!(report.signatures.iter().all(|s| s.trusted));
    assert!(cose::open(&both, b"", opts).is_err());
    assert!(cose::open(&both, sign.aad, embedded()).is_err());
    assert!(cose::open(
        &both,
        sign.aad,
        Options {
            policy: Policy::PostQuantum,
            ..opts
        }
    )
    .is_err());
    let mut limited = opts;
    limited.limits.signatures = 1;
    assert!(cose::verify(&both, sign.aad, limited).is_err());
    assert!(cose::append(
        &raw,
        &b,
        cose::SignOptions {
            limits: limited.limits,
            ..sign
        }
    )
    .is_err());
    let mut extra = raw;
    extra.push(0);
    assert!(cose::verify(&extra, sign.aad, opts).is_err());
}

#[test]
fn dual_and_atomic_hybrids() {
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(|| {
            let opts = Options {
                policy: Policy::Hybrid,
                ..embedded()
            };
            let first = xml::sign(INPUT, &key("p384"), true).unwrap();
            let dual = xml::sign(&first, &key("ml-dsa-44"), true).unwrap();
            assert!(!xml::verify(&first, opts).unwrap().valid());
            assert!(xml::verify(&dual, opts).unwrap().valid());
            let wrong = dual.replace(
                "xmlns:ds=\"http://www.w3.org/2000/09/xmldsig#\"",
                "xmlns:ds=\"urn:wrong\"",
            );
            assert!(xml::verify(&wrong, opts).is_err());
            let atomic = key("mldsa44-ed25519-sha512");
            let signed = xml::sign(INPUT, &atomic, false).unwrap();
            assert!(xml::verify(&signed, opts).unwrap().valid());
            let sig = atomic.sign(b"data", b"lab").unwrap();
            assert!(!atomic.verification_key().verify(b"data", &sig, b""));
            assert!(atomic.sign(b"data", &[0; 256]).is_err());
        })
        .unwrap()
        .join()
        .unwrap();
}
