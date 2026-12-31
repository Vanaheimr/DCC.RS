use vanaheimr_dcc::{
    decision::{Bounds, ConformityRule},
    dsi::{Quantity, Uncertainty},
    gum::DccGum,
    monte_carlo::{compare_intervals, Adaptive, Coverage, Interval, Limits, ValidationStatus},
    parse_decimal, Decimal, Error,
};

fn d(s: &str) -> Decimal {
    parse_decimal(s).unwrap()
}

#[test]
fn endpoint_precision_and_metadata() {
    let gum = Quantity::real(
        "0",
        r"\volt",
        Some(Uncertainty::expanded("2", "2", "0.95").unwrap()),
    )
    .unwrap();
    let interval = |hi: &str, p: &str, unit: &str| {
        Quantity::real(
            "0",
            unit,
            Some(Uncertainty::coverage_interval(&d("1"), &d("-1.95"), &d(hi), &d(p)).unwrap()),
        )
        .unwrap()
    };
    let check = |hi, p, unit| compare_intervals(&gum, &interval(hi, p, unit), 2);
    assert!(check("2.05", "0.950", r"\volt").unwrap().agree);
    assert!(
        !check("2.0500000000000000000000000001", ".95", r"\volt")
            .unwrap()
            .agree
    );
    assert!(check("2", ".90", r"\volt").is_err());
    assert!(check("2", ".95", r"\milli\volt").is_err());
}

#[test]
fn validation_uses_a_stricter_stopping_criterion() {
    let g = DccGum::from_covariance(&[vec![d("1")]])
        .unwrap()
        .propagate(&[d("1")], &d("1"))
        .unwrap();
    let mut c = Coverage::new(d(".95")).unwrap();
    let options = Adaptive {
        digits: 2,
        max_batches: 2,
    };
    let run = |offset: &str, estimate: &str| {
        let mut i = 0;
        g.validate_with_monte_carlo(&d(estimate), options, &c, Interval::Symmetric, || {
            let x = if i % 2 == 0 { d("-1") } else { d("1") };
            i += 1;
            Ok(if i > 10000 {
                x.checked_add(&d(offset))?
            } else {
                x
            })
        })
        .unwrap()
    };
    let report = run(".02", "0");
    assert!(report.comparison.agree);
    assert_eq!(report.status, ValidationStatus::Inconclusive);
    assert_eq!(report.simulation.tolerances[0], d(".01"));
    assert_eq!(run("0", "0").status, ValidationStatus::Validated);
    assert_eq!(run("0", ".051").status, ValidationStatus::NotValidated);
    c.limits.trials = 19999;
    assert!(matches!(
        g.validate_with_monte_carlo(&d("0"), options, &c, Interval::Symmetric, || panic!(
            "over budget"
        )),
        Err(Error::Limit(_))
    ));
}

#[test]
fn probabilities_and_acceptance_are_distinct() {
    let t = Bounds::new(None, Some(&d("0"))).unwrap();
    let r = ConformityRule::guarded(t, &d(".1")).unwrap();
    let rejected = r.normal(&d("0"), &d("1"), None).unwrap();
    assert_eq!(rejected.producer, Some(d(".5")));
    assert_eq!(rejected.consumer, None);
    let pass = r.normal(&d("-.1"), &d("1"), Some(&d("0"))).unwrap();
    assert_eq!(pass.consumer, Some(d(".5")));
    assert_eq!(pass.producer, None);
    let interval = r.interval(&d("0"), &d("0"), &d("1"), &d(".95")).unwrap();
    assert_eq!((interval.minimum, interval.maximum), (d("0"), d("1")));
    assert!(r.capability(&d(".1")).is_err());
    assert!(r.samples(&d("0"), &[], Limits::default()).is_err());
}
#[test]
fn global_risks_are_joint_events() {
    let r = ConformityRule::new(Bounds::new(None, Some(&d("0"))).unwrap(), None).unwrap();
    // Two independent standard normals give a 45-degree wedge for each error.
    let risk = r.global_normal(&d("0"), &d("1"), &d("1"), &d("0")).unwrap();
    assert_eq!((risk.consumer, risk.producer), (d(".125"), d(".125")));
    assert_eq!((risk.conformity, risk.acceptance), (d(".5"), d(".5")));
    let pairs = [
        [d("1"), d("0")],
        [d("0"), d("1")],
        [d("0"), d("0")],
        [d("1"), d("1")],
    ];
    let empirical = r.global_samples(&pairs, Limits::default()).unwrap();
    assert_eq!(
        (empirical.consumer, empirical.producer),
        (d(".25"), d(".25"))
    );
    assert!(matches!(
        r.global_samples(
            &pairs,
            Limits {
                trials: 4,
                values: 7
            }
        ),
        Err(Error::Limit(_))
    ));
}
