#![cfg(not(target_arch = "wasm32"))]

use vanaheimr_dcc::{
    signatures::{cose, xml, Algorithm, Options, Policy, SigningKey, Trust},
    Document,
};
use zeroize::Zeroizing;

fn profile(name: &str) -> Algorithm {
    name.parse().unwrap()
}

fn generated(name: &str) -> SigningKey {
    SigningKey::generate(profile(name)).unwrap()
}

#[test]
fn encrypted_pem_is_fresh_and_bound_to_the_profile() {
    let a = profile("p256");
    let key = SigningKey::generate(a).unwrap();
    let password = "µ-test-🔐";
    let pem = || {
        key.to_encrypted_pkcs8_pem_with_iterations(password, 1000)
            .unwrap()
    };
    let first = pem();
    assert!(first.starts_with("-----BEGIN ENCRYPTED PRIVATE KEY-----"));
    assert!(first != pem());
    let imported = SigningKey::from_encrypted_pkcs8_pem(a, &first, password).unwrap();
    assert!(key.to_pkcs8_der().unwrap().as_bytes() == imported.to_pkcs8_der().unwrap().as_bytes());
    assert_eq!(
        key.verification_key().spki(),
        imported.verification_key().spki()
    );
    let signed = imported.sign(b"message", &[]).unwrap();
    assert!(key.verification_key().verify(b"message", &signed, &[]));
    assert!(SigningKey::from_encrypted_pkcs8_pem(a, &first, "wrong").is_err());
    assert!(SigningKey::from_encrypted_pkcs8_pem(profile("p384"), &first, password).is_err());
    for bad in [
        first.replace("ENCRYPTED PRIVATE KEY", "PRIVATE KEY"),
        first.repeat(2),
        "a".repeat(8193),
    ] {
        assert!(SigningKey::from_encrypted_pkcs8_pem(a, &bad, password).is_err());
    }
    for iterations in [0, 10_000_001] {
        assert!(key
            .to_encrypted_pkcs8_pem_with_iterations(password, iterations)
            .is_err());
    }
    assert!(key
        .to_encrypted_pkcs8_pem_with_iterations("", 1000)
        .is_err());
}

#[test]
fn restored_composite_signs_xml_and_cose_with_the_original_public_key() {
    let source = include_str!("fixtures/certificate.xml");
    let payload = Document::parse(source).unwrap().to_mcbor().unwrap();
    let algorithm = profile("mldsa44-ecdsa-p256-sha256");
    let original = SigningKey::generate(algorithm).unwrap();
    let pins = [original.verification_key().clone()];
    let options = Options {
        policy: Policy::Hybrid,
        trust: Trust::Pinned(&pins),
        ..Default::default()
    };
    let password = "disposable test key";
    let pem = original.to_encrypted_pkcs8_pem(password).unwrap();
    drop(original);
    let restored = SigningKey::from_encrypted_pkcs8_pem(algorithm, &pem, password).unwrap();

    let signed = xml::sign(source, &restored, false).unwrap();
    let report = xml::verify(&signed, options).unwrap();
    assert!(report.authenticated && report.valid());
    let signed = cose::sign(&payload, &restored, Default::default()).unwrap();
    let (report, recovered) = cose::open(&signed, &[], options).unwrap();
    assert!(report.authenticated && report.valid());
    assert_eq!(payload, recovered);
}

#[test]
fn reject_wrong_identifiers_trailing_data_and_inconsistent_components() {
    for (name, other) in [
        ("p521", "p384"),
        ("ed25519", "ed448"),
        ("ml-dsa-44", "hash-ml-dsa-44-with-sha512"),
        ("slh-dsa-sha2-128f", "hash-slh-dsa-sha2-128f-with-sha256"),
        ("mldsa44-ecdsa-p256-sha256", "mldsa65-ecdsa-p256-sha512"),
        ("mldsa87-ed448-shake256", "mldsa65-ed25519-sha512"),
    ] {
        let a = profile(name);
        let key = generated(name);
        let der = key.to_pkcs8_der().unwrap();
        let data = der.as_bytes();
        let restored = SigningKey::from_pkcs8_der(a, data).unwrap();
        assert_eq!(
            key.verification_key().spki(),
            restored.verification_key().spki()
        );
        assert!(SigningKey::from_pkcs8_der(profile(other), data).is_err());
        assert!(SigningKey::from_pkcs8_der(a, &data[..data.len() - 1]).is_err());
        let mut changed = Zeroizing::new(data.to_vec());
        changed.push(0);
        assert!(SigningKey::from_pkcs8_der(a, &changed).is_err());
        changed.pop();
        // These final fields are the copied EC point, the SLH root, or
        // the embedded EC curve identifier, respectively.
        if matches!(
            name,
            "p521" | "slh-dsa-sha2-128f" | "mldsa44-ecdsa-p256-sha256"
        ) {
            *changed.last_mut().unwrap() ^= 1;
            assert!(SigningKey::from_pkcs8_der(a, &changed).is_err());
        }
    }
}

#[test]
fn rsa_padding_profiles_share_the_same_pkcs8_but_not_composite_identifiers() {
    let key = generated("rsa-sha256");
    let der = key.to_pkcs8_der().unwrap();
    let pss = SigningKey::from_pkcs8_der(profile("sha512-rsa-MGF1"), der.as_bytes()).unwrap();
    assert_eq!(pss.verification_key().spki(), key.verification_key().spki());
    assert!(
        SigningKey::from_pkcs8_der(profile("mldsa65-rsa3072-pss-sha512"), der.as_bytes()).is_err()
    );
    let mut bad = Zeroizing::new(der.as_bytes().to_vec());
    *bad.last_mut().unwrap() ^= 1;
    assert!(SigningKey::from_pkcs8_der(profile("rsa-sha256"), &bad).is_err());
}
