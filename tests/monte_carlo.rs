use vanaheimr_dcc::{dsi::Quantity, monte_carlo::*, parse_decimal as d, Decimal, Error, Result};

fn samples(xs: &[i32]) -> Vec<Decimal> {
    xs.iter().map(|&x| Decimal::from_int(x).unwrap()).collect()
}
#[test]
fn scalar_ranks_and_extreme_scales() -> Result<()> {
    let c = Coverage::new(d(".5")?)?;
    let x = samples(&[1, 0, 2, 3, 4]);
    for rule in [Interval::Symmetric, Interval::Shortest] {
        let t = summarize(&x, &c, rule)?;
        assert_eq!(
            (t.lower.to_string(), t.upper.to_string()),
            ("0".into(), "3".into())
        );
        assert_eq!(t.estimate, d("2")?);
        let xml = t.to_dsi(r"\volt")?.to_xml();
        assert_eq!(Quantity::parse(&xml)?.to_xml(), xml);
    }
    assert_eq!(x[0], d("1")?);
    let tiny = d("1e-28")?;
    let t = summarize(
        &[d("-1e-28")?, d("0")?, tiny.clone()],
        &c,
        Interval::Symmetric,
    )?;
    assert_eq!(t.u, tiny);
    let offset = d("1e20")?;
    let y = x[..3]
        .iter()
        .map(|v| offset.checked_add(v))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    assert_eq!(summarize(&y, &c, Interval::Shortest)?.u, d("1")?);
    assert!(Coverage::new(d("1")?).is_err());
    Ok(())
}
#[test]
fn gaussian_covariance_and_stream_continuity() -> Result<()> {
    let mut random = Sampler::new(0);
    let mut same = Sampler::new(0);
    let cov = [samples(&[1, 1]), samples(&[1, 1])];
    let gaussian = Gaussian::new(samples(&[5, 3]), &cov)?;
    let v = gaussian.draw(&mut random)?;
    assert_eq!(
        v[0].checked_sub(&v[1])?.compare_quantity(&d("2")?),
        std::cmp::Ordering::Equal
    );
    for _ in 0..2 {
        same.normal(&d("0")?, &d("1")?)?;
    }
    assert_eq!(random.uniform()?, same.uniform()?);
    assert!(Gaussian::new(samples(&[0, 0]), &[samples(&[1, 2]), samples(&[2, 1])]).is_err());
    assert!(Gaussian::new(samples(&[0, 0]), &[samples(&[1, 1]), samples(&[0, 1])]).is_err());
    assert!(random.normal(&d("1")?, &d("-1")?).is_err());
    Ok(())
}
#[test]
fn singular_support_and_ties() -> Result<()> {
    let rows: Vec<_> = (-2..=2).map(|i| samples(&[7, i, -2 * i])).collect();
    let c = Coverage::new(d("0.8")?)?;
    for region in [Region::Rectangular, Region::Ellipsoidal] {
        let r = summarize_many(&rows, &c, region)?;
        assert_eq!(r.rank, 1);
        assert_eq!(r.covered, 5);
        assert_eq!(r.correlation[0][0], None);
        assert_eq!(r.correlation[1][2], Some(d("-1")?));
        assert_eq!(r.covariance[1][2], d("-5")?);
        for compact in [true, false] {
            let q = r.to_dsi(&[r"\one", r"\volt", r"\ampere"], compact)?;
            assert_eq!(Quantity::parse(&q.to_xml())?.to_xml(), q.to_xml());
        }
    }
    let g = smallest_region(&rows, 2, &c)?;
    // Both signs occupy two cells with two trials each. The origin lies
    // on both bin edges and belongs to a third cell, outside the top 80%.
    assert_eq!(g.covered, 4);
    assert_eq!(g.cells.len(), 2);
    assert_eq!(g.cells[0].indices, [0, 0, 1]);
    assert_eq!(g.cells[1].indices, [0, 1, 0]);
    assert!(g.cells.iter().all(|cell| cell.count == 2));
    Ok(())
}
#[test]
fn validate_budgets_before_sampling() -> Result<()> {
    let mut c = Coverage::new(d(".95")?)?;
    let a = Adaptive {
        max_batches: 11,
        digits: 2,
    };
    c.limits.trials = 109_999;
    assert!(matches!(
        adaptive_many(a, &c, Region::Ellipsoidal, || panic!()),
        Err(Error::Limit(_))
    ));
    assert!(matches!(
        adaptive(a, &c, Interval::Shortest, || panic!()),
        Err(Error::Limit(_))
    ));
    assert!(propagate(8, &c, Interval::Symmetric, || panic!()).is_err());
    c.limits.values = 9;
    let mut calls = 0;
    assert!(matches!(
        propagate_many(4, &c, Region::Rectangular, || {
            calls += 1;
            Ok(samples(&[1, 2, 3]))
        }),
        Err(Error::Limit(_))
    ));
    assert_eq!(calls, 1);
    assert!(propagate_many(4, &c, Region::Rectangular, || Err(Error::Invalid("model"))).is_err());
    Ok(())
}
#[test]
fn adaptive_constant_and_nonconvergence() -> Result<()> {
    let c = Coverage::new(d(".95")?)?;
    let a = Adaptive {
        max_batches: 2,
        digits: 2,
    };
    let stable = adaptive(a, &c, Interval::Symmetric, || d("17.125"))?;
    assert!(stable.converged);
    assert_eq!(stable.result.trials, 20_000);
    let mut i = 0;
    let shifted = adaptive(a, &c, Interval::Shortest, || {
        i += 1;
        Ok(Decimal::from_int(if i <= 10_000 { 0 } else { 2 })?)
    })?;
    assert!(!shifted.converged);
    assert_eq!(shifted.result.estimate, d("1")?);
    Ok(())
}
