#![cfg(feature = "assessment-json")]

use serde_json::{json, Value};
use vanaheimr_dcc::{assessment::*, Document, Error};

fn draft() -> String {
    include_str!("fixtures/certificate.xml")
        .replace("<text><content>Before</content></text>", "")
        .replace("<text><content>After</content></text>", "")
        .replace("<quantity ", "<quantity id=\"q1\" ")
}

#[test]
fn the_rule_is_external_and_issuance_preserves_existing_statements() {
    let rule = json!({"unit":"\\volt","mode":"binary","tolerance":{"upper":"1"}}).to_string();
    let xml = issue_statements(&draft(), &rule).unwrap();
    let bytes = Document::parse(&xml).unwrap().to_mcbor().unwrap();
    let verdict = check_statements(&xml, &rule).unwrap();
    assert_eq!(check_mcbor_statements(&bytes, &rule).unwrap(), verdict);
    assert!(check_mcbor_statements(&bytes[..bytes.len() - 1], &rule).is_err());
    let other = rule.replace("\"1\"", "\"2\"");
    // A wider limit still yields pass. Its rule description differs.
    for source in [
        check_statements(&xml, &other),
        check_mcbor_statements(&bytes, &other),
    ] {
        let r: Value = serde_json::from_str(&source.unwrap()).unwrap();
        assert_eq!(r["statuses"], json!(["pass"]));
        assert_eq!(r["valid"], true);
        assert_eq!(r["consistent"], false);
    }
    assert!(issue_statements(&xml, &rule).is_err());
    assert!(check_statements(&draft(), &rule).is_err());
}

#[test]
fn exact_guard_edges_and_missing_uncertainty() {
    let rule =
        json!({"unit":"\\volt","mode":"nonBinary","tolerance":{"upper":"1"},"multiplier":".5"})
            .to_string();
    assert_eq!(
        decide(&rule, ".8", r"\volt", Some(".4")).unwrap(),
        "conditionalPass"
    );
    assert_eq!(
        decide(&rule, "1.2", r"\volt", Some(".4")).unwrap(),
        "conditionalFail"
    );
    assert!(decide(&rule, ".8", r"\volt", None).is_err());
    assert!(decide(
        &rule.replace("multiplier", "multipier"),
        ".8",
        r"\volt",
        Some(".4")
    )
    .is_err());
    assert!(decide(&rule, ".8", r"\volt", Some("-.4")).is_err());
    assert!(decide(&rule, ".8", r"\ampere", Some(".4")).is_err());
}

#[test]
fn singular_support_and_high_precision_samples() {
    let rule = json!({"units":["\\one","\\one"],
        "tolerance":{"center":["0","0"],"shape":[["1","-1"],["-1","1"]]},
        "acceptance":{"box":[{"upper":"1"},{"lower":"-1"}]}})
    .to_string();
    let r: Value = serde_json::from_str(
        &decide_joint(&rule, r#"["1","-0.999999999999999999999999999999"]"#).unwrap(),
    )
    .unwrap();
    assert_eq!(r["conforms"], false);
    assert_eq!(r["accepted"], true);
    assert!(decide_joint(&rule, r#"["0"]"#).is_err());
}

#[test]
fn joint_limits_include_both_halves_of_each_pair() {
    let mut options = json!({"kind":"pairs","units":["\\one","\\one"],
        "tolerance":{"box":[{"upper":"0"},{"upper":"0"}]},
        "pairs":[[["0","0"],["1","1"]]], "maxValues":4});
    let r: Value = serde_json::from_str(&assess_joint(&options.to_string()).unwrap()).unwrap();
    assert_eq!(r, json!({"pc":"1","pa":"0","consumer":"0","producer":"1"}));
    options["maxValues"] = json!(3);
    assert!(matches!(
        assess_joint(&options.to_string()),
        Err(Error::Limit(_))
    ));
}
