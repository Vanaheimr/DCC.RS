use vanaheimr_dcc::{gum::DccGum, Decimal};
fn row(values: &[&str]) -> Vec<Decimal> {
    values.iter().map(|x| Decimal::parse(x).unwrap()).collect()
}
fn k() -> Decimal {
    Decimal::from_int(2).unwrap()
}

#[test]
fn signed_cross_covariance_and_independent_roots() {
    let model =
        DccGum::from_correlations(&row(&["2", "3"]), &[row(&["1", "0.5"]), row(&["0.5", "1"])])
            .unwrap();
    let joint = model
        .propagate_many(&[row(&["1", "1"]), row(&["1", "-1"])], &k())
        .unwrap();
    assert_eq!(joint.outputs[0].variance.to_string(), "19");
    assert_eq!(joint.outputs[1].variance.to_string(), "7");
    assert_eq!(joint.covariance[0][1].to_string(), "-5");
    assert!(joint.outputs[0]
        .standard_uncertainty
        .to_string()
        .starts_with("4.35889894354067355223"));
    assert!(joint.outputs[1]
        .expanded_uncertainty
        .to_string()
        .starts_with("5.291502622129181181"));
}

#[test]
fn exact_cancellation_and_zero_pivot() {
    let model = DccGum::from_correlations(
        &row(&["1e20", "1e20", "1e-28"]),
        &[
            row(&["1", "1", "0"]),
            row(&["1", "1", "0"]),
            row(&["0", "0", "1"]),
        ],
    )
    .unwrap();
    let output = model.propagate(&row(&["1", "-1", "1"]), &k()).unwrap();
    assert_eq!(
        output.standard_uncertainty.to_string(),
        "0.0000000000000000000000000001"
    );
    assert_eq!(
        output.expanded_uncertainty.to_string(),
        "0.0000000000000000000000000002"
    );
    assert!(DccGum::from_covariance(&[row(&["0", "1"]), row(&["1", "1"])]).is_err());
}

#[test]
fn checks_covariance_units_before_propagating() {
    let covariance = [row(&["4", "1"]), row(&["1", "9"])];
    let mut units = [
        vec![r"\volt\tothe{2}".into(), r"\volt\milli\ampere".into()],
        vec![
            r"\milli\ampere\volt".into(),
            r"\milli\ampere\tothe{2}".into(),
        ],
    ];
    DccGum::from_covariance_with_units(&covariance, &units).unwrap();
    units[0][1] = r"\volt\ampere".into();
    assert!(DccGum::from_covariance_with_units(&covariance, &units).is_err());
}

#[test]
fn rejects_indefinite_or_malformed_matrices() {
    let invalid = [
        row(&["1", "0.9", "0.9"]),
        row(&["0.9", "1", "-0.9"]),
        row(&["0.9", "-0.9", "1"]),
    ];
    assert!(DccGum::from_correlations(&row(&["0", "0", "0"]), &invalid).is_err());
    assert!(DccGum::from_covariance(&[row(&["1", "0"]), row(&["1", "1"])]).is_err());
    assert!(DccGum::from_covariance(&[]).is_err());
    assert!(DccGum::from_covariance(&vec![row(&["0"]); 65]).is_err());
    let model = DccGum::from_covariance(&[row(&["1"])]).unwrap();
    assert!(model.propagate(&[], &k()).is_err());
    assert!(model
        .propagate(&row(&["1"]), &Decimal::from_int(0).unwrap())
        .is_err());
}
