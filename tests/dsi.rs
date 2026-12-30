use std::ops::Bound::{Excluded, Included, Unbounded};
use vanaheimr_dcc::{
    dsi::{Estimate, Number, Quantity, Uncertainty, Unit, Values},
    DigitalCalibrationCertificate as Certificate, Error, Limits,
};

const XML: &str = include_str!("data/voltage.xml");

fn parse(body: &str) -> vanaheimr_dcc::Result<Quantity> {
    Quantity::parse(&body.replacen('>', " xmlns=\"https://ptb.de/si\">", 1))
}

#[test]
fn exact_numbers_keep_lexical_and_numeric_information() {
    for (s, value) in [
        ("+.500", "0.500"),
        ("1.", "1"),
        ("-0.00e-2", "0.0000"),
        ("123.e2", "12300"),
        ("9007199254740993.000", "9007199254740993.000"),
    ] {
        let n = s.parse::<Number>().unwrap();
        assert_eq!(n.to_string(), s);
        assert_eq!(n.decimal().unwrap().to_string(), value);
        assert_eq!(n.is_negative_zero(), s.starts_with("-0"));
    }
    assert!("NaN".parse::<Number>().unwrap().is_nan());
    for bad in [
        "", ".", "+.", "NaN ", "INF", "0,01", "1e", "1..2", "1e20000", "- 1", "1<value>",
    ] {
        assert!(bad.parse::<Number>().is_err(), "{bad}");
    }
    assert!(matches!(
        "1".repeat(2049).parse::<Number>(),
        Err(Error::Limit(_))
    ));
}

#[test]
fn prefix_conversion_preserves_scale_and_sign_and_checks_the_whole_product() {
    let source: Unit = r"\milli\volt\tothe{2}\second\tothe{-1}".parse().unwrap();
    let target: Unit = r"\volt\tothe{2}\second\tothe{-1}".parse().unwrap();
    assert_eq!(source.factors().unwrap()[1].power, -1);
    let convert = |s: &str| {
        source
            .convert(&s.parse().unwrap(), &target)
            .unwrap()
            .to_string()
    };
    assert_eq!(convert("90.00"), "0.00009000");
    assert_eq!(convert("-0.0"), "-0.0000000");
    assert!(source
        .convert(&"1".parse().unwrap(), &r"\volt".parse().unwrap())
        .is_err());
    let opaque: Unit = r"\unspecified".parse().unwrap();
    assert_eq!(opaque.as_str(), r"\unspecified");
    assert!(opaque.factors().is_err());
    assert!(r"\milli".parse::<Unit>().unwrap().factors().is_err());
}

#[test]
fn construct_and_replace_quantities_without_an_xml_template() {
    let doc = Certificate::parse_quantities(XML).unwrap();
    let components = Quantity::rows(vec![
        Quantity::cartesian("2.30", "-0.00", r"\volt").unwrap(),
        Quantity::polar("3.40", "-.20", r"\volt", r"\radian").unwrap(),
    ])
    .unwrap();
    let nested = Quantity::List {
        label: None,
        time: None,
        children: vec![components],
    };
    let quantities = [
        Quantity::real(
            "1.000",
            r"\volt",
            Some(Uncertainty::standard("0.001").unwrap()),
        )
        .unwrap(),
        Quantity::real(
            "1.000",
            r"\volt",
            Some(Uncertainty::expanded("0.002", "2", "0.95").unwrap()),
        )
        .unwrap(),
        Quantity::constant("9.80665", r"\metre\second\tothe{-2}", Some("0.00001")).unwrap(),
        Quantity::interval(Excluded("-0.00"), Included("1.000"), r"\volt").unwrap(),
        Quantity::Hybrid(vec![nested]),
    ];
    for q in &quantities {
        let xml = doc.with_quantity(0, q).unwrap();
        let other = Certificate::parse_quantities(&xml).unwrap();
        assert_eq!(other.quantities()[0].to_xml(), q.to_xml());
        assert_eq!(other.to_xml().unwrap(), xml);
        assert_eq!(other.identifier(), doc.identifier());
    }
    let Quantity::Measurement(interval) = &quantities[3] else {
        panic!()
    };
    let Values::Interval(lower, upper) = &interval.values else {
        panic!()
    };
    assert!(!lower.included() && upper.included());
    assert!(Quantity::interval(Unbounded, Included("1"), r"\volt").is_err());
    assert!(Quantity::rows(vec![quantities[0].clone(), quantities[2].clone()]).is_err());
    assert!(Uncertainty::standard("-0.00").is_err());
    for (k, p) in [("0.9", "0.95"), ("2e0", "0.95"), ("2", "1.01"), ("2", "-0")] {
        assert!(Uncertainty::expanded("0.1", k, p).is_err());
    }
}

#[test]
fn shared_metadata_and_uncertainty_are_not_duplicated() {
    let q = parse(
        r"<realList>
        <listQuantityTypeQUDT>Voltage</listQuantityTypeQUDT>
        <listUnit>\volt</listUnit><listSignificantDigit>4</listSignificantDigit>
        <listMeasurementUncertaintyUnivariate><standardMU><valueStandardMU>0.010</valueStandardMU>
        <degreesOfFreedom>INF</degreesOfFreedom></standardMU></listMeasurementUncertaintyUnivariate>
        <real><value>1.200</value></real>
        <real><quantityTypeSIDF>current</quantityTypeSIDF><value>-0.0000</value>
        <unit>\ampere</unit><significantDigit>5</significantDigit>
        <expandedUnc><uncertainty>0.001</uncertainty><coverageFactor>2</coverageFactor>
        <coverageProbability>NaN</coverageProbability></expandedUnc></real></realList>",
    )
    .unwrap();
    let Quantity::Series(s) = &q else { panic!() };
    let a = s.row(0).unwrap();
    assert_eq!(a.kind, Some("Voltage"));
    assert_eq!(a.unit.as_str(), r"\volt");
    assert!(a
        .uncertainty
        .unwrap()
        .parameters
        .degrees
        .as_ref()
        .unwrap()
        .values()[0]
        .is_infinite());
    let b = s.row(1).unwrap();
    assert_eq!(b.digits, Some("5"));
    assert_eq!(b.kind, Some("current"));
    assert_eq!(b.unit.as_str(), r"\ampere");
    assert_eq!(b.uncertainty.unwrap().kind(), "expandedUnc");
    assert!(b.first.is_negative_zero());
    assert!(s.row(2).is_none());
    assert_eq!(q.to_xml().matches(r"\volt").count(), 1);
    assert_eq!(q.to_xml().matches("<si:standardMU>").count(), 1);
}

#[test]
fn compact_covariances_resolve_column_major_values_and_units() {
    let q = parse(
        r"<complexListXMLList>
        <valueRealXMLList>0.10 -0.00</valueRealXMLList><valueImagXMLList>2 3</valueImagXMLList>
        <unitXMLList>\volt</unitXMLList><measurementUncertaintyBivariateXMLList>
        <rectangularRegionMUXMLList><covarianceMatrixXMLList>
        <columnXMLList><covarianceXMLList><valueXMLList>0.04 -0.010</valueXMLList>
        <unitXMLList>\volt\tothe{2}</unitXMLList></covarianceXMLList></columnXMLList>
        <columnXMLList><covarianceXMLList><valueXMLList>-0.010 0.0900</valueXMLList>
        <unitXMLList>\volt\tothe{2}</unitXMLList></covarianceXMLList></columnXMLList>
        </covarianceMatrixXMLList><coverageFactorXMLList>2.00</coverageFactorXMLList>
        <coverageProbabilityXMLList>0.95</coverageProbabilityXMLList>
        </rectangularRegionMUXMLList></measurementUncertaintyBivariateXMLList>
        </complexListXMLList>",
    )
    .unwrap();
    let Quantity::Measurement(m) = &q else {
        panic!()
    };
    let p = m.point(1).unwrap();
    assert!(p.first.is_negative_zero());
    assert_eq!(p.second.unwrap().as_str(), "3");
    let Estimate::Rectangular(matrix, k, _) = &p.uncertainty.unwrap().estimate else {
        panic!()
    };
    assert_eq!(matrix.get(1, 1).unwrap().0.as_str(), "0.0900");
    assert_eq!(matrix.get(1, 0).unwrap().1.as_str(), r"\volt\tothe{2}");
    assert!(matrix.get(0, 2).is_none());
    assert_eq!(k.at(1, 2).unwrap().as_str(), "2.00");
    assert!(k.at(2, 2).is_none());
    assert_eq!(Quantity::parse(&q.to_xml()).unwrap().to_xml(), q.to_xml());
}

#[test]
fn escape_text_without_treating_it_as_markup() {
    let q=parse("<constant><label>Ω &amp; &lt;Δ&gt;&#13;</label><value>+1.000</value><unit>x&amp;y</unit></constant>").unwrap();
    let xml = q.to_xml();
    assert!(xml.contains("Ω &amp; &lt;Δ&gt;&#13;"));
    assert!(xml.contains("x&amp;y"));
    assert_eq!(Quantity::parse(&xml).unwrap().to_xml(), xml);
}

#[test]
fn reject_invalid_choices_and_inconsistent_columns() {
    for body in [
        "<list></list>","<hybrid></hybrid>","<list><real><value>1</value><unit>x</unit></real></list>",
        "<real><value>0</value><value>1</value><unit>x</unit></real>",
        "<real><value>1</value><unit xmlns='urn:other'>x</unit></real>",
        "<real><value data='x'>1</value><unit>x</unit></real>",
        "<real><value>1</value><unit>x</unit><unitPidSIDF>a</unitPidSIDF><unitPidQUDT>b</unitPidQUDT></real>",
        "<realList><real><value>1</value></real></realList>",
        "<complex><valueMagnitude>1</valueMagnitude><valuePhase>2</valuePhase><unit>x</unit></complex>",
        "<complexListXMLList><valueRealXMLList>1 2</valueRealXMLList><valueImagXMLList>3</valueImagXMLList><unitXMLList>x</unitXMLList></complexListXMLList>",
        "<hybrid><real><value>1</value><unit>x</unit></real><constant><value>2</value><unit>x</unit></constant></hybrid>",
        "<realListXMLList><valueXMLList>1 2 3</valueXMLList><unitXMLList>x y</unitXMLList></realListXMLList>",
        "<constant><value>1</value><unit>x</unit><correlations><valueCorrelation>1.1</valueCorrelation><correlatedQuantityID>a</correlatedQuantityID></correlations></constant>",
    ]{assert!(parse(body).is_err(),"{body}");}
}

#[test]
fn enforce_cumulative_point_limits_and_protect_signatures() {
    let doc = Certificate::parse_quantities(XML).unwrap();
    let q=parse("<realListXMLList><valueXMLList>1 2</valueXMLList><unitXMLList>x</unitXMLList></realListXMLList>").unwrap();
    let changed = doc
        .with_quantity(0, &Quantity::Hybrid(vec![q.clone(), q]))
        .unwrap();
    assert!(Certificate::parse(&changed).is_err());
    let limits = Limits {
        readings: 4,
        ..Default::default()
    };
    assert!(Certificate::parse_quantities_with_limits(&changed, limits).is_ok());
    assert!(matches!(
        Certificate::parse_quantities_with_limits(
            &changed,
            Limits {
                readings: 3,
                ..limits
            }
        ),
        Err(Error::Limit("readings"))
    ));
    let signed=changed.replace("</dcc:digitalCalibrationCertificate>",r##"<ds:Signature xmlns:ds="http://www.w3.org/2000/09/xmldsig#"/></dcc:digitalCalibrationCertificate>"##);
    let cert = Certificate::parse_quantities(&signed).unwrap();
    assert!(cert.has_signature());
    assert_eq!(cert.as_xml(), signed);
    assert!(cert.to_xml().is_err());
    assert!(cert.with_quantity(0, &cert.quantities()[0]).is_err());
}

#[test]
fn scalar_profile_never_mistakes_a_constant_for_a_reading() {
    let xml = XML.replace("si:real", "si:constant");
    assert!(matches!(
        Certificate::parse(&xml),
        Err(Error::Unsupported(_))
    ));
    let doc = Certificate::parse_quantities(&xml).unwrap();
    assert_eq!(doc.quantities()[0].name(), "constant");
    assert!(doc.with_quantity(0, &Quantity::Hybrid(Vec::new())).is_err());
    assert!(Quantity::constant("1", "bad\0unit", None).is_err());
}

#[test]
fn nested_lists_obey_the_supplied_depth_bound() {
    let xml = format!(
        r#"<list xmlns="https://ptb.de/si">{}<realList><listUnit>x</listUnit><real><value>1</value></real></realList>{}</list>"#,
        "<list>".repeat(24),
        "</list>".repeat(24)
    );
    let limits = Limits {
        depth: 28,
        ..Limits::default()
    };
    assert!(Quantity::parse_with_limits(&xml, limits).is_ok());
    assert!(matches!(
        Quantity::parse_with_limits(
            &xml,
            Limits {
                depth: 27,
                ..limits
            }
        ),
        Err(Error::Limit("XML depth"))
    ));
    assert!(Quantity::parse(&xml.replace("https://ptb.de/si", "urn:wrong")).is_err());
}

#[test]
fn dependencies_and_correlations_keep_ids_and_signs() {
    let q=parse(r"<real><value>-1.25</value><unit>\metre</unit>
        <measurementUncertaintyUnivariate><dependenciesMU>
        <inputQuantityID>x y</inputQuantityID><valueContributionMU>0.0300 -0.0400</valueContributionMU>
        <effectiveDegreesOfFreedom>20</effectiveDegreesOfFreedom>
        </dependenciesMU></measurementUncertaintyUnivariate></real>").unwrap();
    let Quantity::Measurement(m) = &q else {
        panic!()
    };
    let Estimate::Dependencies(entries) = &m.uncertainty.as_ref().unwrap().estimate else {
        panic!()
    };
    assert_eq!(entries[0].inputs.values(), ["x", "y"]);
    assert_eq!(entries[0].contributions.values()[1].as_str(), "-0.0400");
    let xml = q.to_xml();
    assert!(Quantity::parse(&xml.replace("x y", "x")).is_err());
    let constant = parse(
        r"<constant><value>0.0</value><unit>\metre</unit>
        <correlations><valueCorrelation>1 -1 NaN</valueCorrelation>
        <correlatedQuantityID>x y z</correlatedQuantityID></correlations></constant>",
    )
    .unwrap();
    let Quantity::Measurement(c) = constant else {
        panic!()
    };
    let corr = c.constant.unwrap().parameters.correlations.unwrap();
    assert!(corr.coefficients.values()[2].is_nan());
    assert_eq!(corr.ids.values()[1], "y");
}
