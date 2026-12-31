use vanaheimr_dcc::{
    calibration::{CalibrationCurve, Mpe},
    dsi::{Matrix, Quantity},
    gum::{student_factor, DccGum, Degrees},
    parse_decimal as parse, Decimal, Measurement,
};
fn d(s: &str) -> Decimal {
    parse(s).unwrap()
}
fn read(s: &str) -> Measurement {
    Measurement::parse(s).unwrap()
}
fn same(a: &Decimal, b: &str) {
    assert!(a.compare_quantity(&d(b)).is_eq(), "{a} vs {b}")
}
fn finite(x: &str) -> Degrees {
    Degrees::Finite(d(x))
}

#[test]
fn welch_satterthwaite_uses_the_unrounded_ratio() {
    let g = DccGum::from_covariance(&[vec![d("1"), d("0")], vec![d("0"), d("1")]]).unwrap();
    let b = g
        .budget_for_probability(
            &[d("1"), d("1.0000000000000001")],
            &[finite("1"), finite("1")],
            &d(".95"),
        )
        .unwrap();
    let c = b.coverage.unwrap();
    let (Degrees::Finite(e), Degrees::Finite(t)) = (c.effective, c.table) else {
        panic!("finite degrees")
    };
    same(&e, "2");
    same(&t, "1");
    same(&b.result.coverage_factor, "12.7062047361747046");
    assert!(g
        .budget_for_probability(&[d("0"), d("0")], &[finite("2"), finite("1")], &d(".95"))
        .is_err());
}
#[test]
fn factors_cover_tails_and_the_normal_limit() {
    for (p, n, expected) in [
        (".5", finite("1.99"), "1"),
        (".95", finite("511"), "1.9646172223304040"),
        (".95", finite("512"), "1.9646081128301985"),
        (".999999999999", Degrees::Infinite, "7.1305068481713245"),
        (
            ".999999999999",
            finite("1"),
            "636619772367.5813430755345299",
        ),
    ] {
        same(&student_factor(&d(p), &n).unwrap(), expected)
    }
    assert!(student_factor(&d("1"), &Degrees::Infinite).is_err());
    assert!(student_factor(&d(".95"), &finite(".99")).is_err());
}
#[test]
fn signed_allocation_survives_both_matrix_formats() {
    let columns = [vec![d("1"), d("1.5")], vec![d("1.5"), d("4")]];
    let units = vec![vec![r"\one".to_owned(); 2]; 2];
    let row = [d("1"), d("-1")];
    for compact in [true, false] {
        let xml = Matrix::new(&columns, &units, compact).unwrap().to_xml();
        let g = Matrix::parse(&xml).unwrap().gum().unwrap();
        let b = g.budget(&row, &d("2")).unwrap();
        same(&b.pairs[0].cross, "-3");
        same(b.inputs[0].fraction.as_ref().unwrap(), "-.25");
        same(b.inputs[1].fraction.as_ref().unwrap(), "1.25");
        assert!(g
            .budget_for_probability(&row, &[finite("3"), Degrees::Infinite], &d(".95"))
            .is_err());
        assert!(g
            .budget_for_probability(&row, &[Degrees::Infinite, Degrees::Infinite], &d(".95"))
            .is_ok());
    }
    let cancel = DccGum::from_covariance(&[vec![d("1"); 2], vec![d("1"); 2]])
        .unwrap()
        .budget(&row, &d("1"))
        .unwrap();
    assert!(cancel.inputs.iter().all(|x| x.fraction.is_none()));
}
#[test]
fn correlated_curve_uses_sorted_right_hand_chord() {
    let r = ["8 V", "0 V", "2 V"].map(read);
    let i = ["4000 mV", "0 V", "2 V"].map(read);
    let live = read("(2 ±1) V");
    let identity = (0..4)
        .map(|a| {
            (0..4)
                .map(|b| if a == b { d("1") } else { d("0") })
                .collect()
        })
        .collect::<Vec<_>>();
    for compact in [true, false] {
        let wire = |xs: &[Measurement]| {
            Quantity::parse(&Quantity::from_measurements(xs, compact).unwrap().to_xml()).unwrap()
        };
        let curve = CalibrationCurve::from_dsi(&wire(&r), &wire(&i)).unwrap();
        let y = curve
            .evaluate_correlated(&live, &identity, &d("2"), false)
            .unwrap();
        assert_eq!(y.segment, 1);
        same(&y.combined, "6");
        assert!(curve.evaluate(&read("5 V"), false).is_err());
        assert!(curve.evaluate(&read("5 V"), true).unwrap().extrapolated);
        assert!(curve.evaluate(&read("2 A"), false).is_err());
        assert!(curve
            .evaluate_correlated(&live, &identity[..3], &d("2"), false)
            .is_err());
    }
    assert!(CalibrationCurve::new(&r, &["1 V", "1000 mV", "2 V"].map(read)).is_err());
}
#[test]
fn mpe_is_inclusive_and_can_exhaust_the_entire_limit() {
    let rule = Mpe {
        percent: d(".1"),
        floor: d(".01"),
        guarded: true,
    };
    let exact = rule
        .check(
            &read("(100050 ±40) mV, k=2"),
            &read("(100 ±0.03) V, k=2"),
            &d("2"),
        )
        .unwrap();
    same(&exact.guard, ".05");
    assert!(exact.compliant);
    let over = rule
        .check(&read("0 V"), &read("(0 ±0.02) V, k=2"), &d("2"))
        .unwrap();
    same(&over.guard, "-.01");
    assert!(!over.compliant);
}
