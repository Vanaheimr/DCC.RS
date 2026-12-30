# Digital Calibration Certificates for Rust

[![CI](https://github.com/Vanaheimr/DCC.RS/actions/workflows/ci.yml/badge.svg)](https://github.com/Vanaheimr/DCC.RS/actions/workflows/ci.yml)
[![Nightly](https://github.com/Vanaheimr/DCC.RS/actions/workflows/nightly.yml/badge.svg)](https://github.com/Vanaheimr/DCC.RS/actions/workflows/nightly.yml)

A native Rust port of selected [DCC.NET](https://github.com/Vanaheimr/DCC.NET)
and [DCC.TS](https://github.com/Vanaheimr/DCC.TS) features for PTB **DCC 3.4.0-rc.4**
and **D-SI 2.3.0**. The first release focuses on single real measurements and
first-order propagation with correlated inputs.

## Read and replace a measurement

```rust
use vanaheimr_dcc::{DigitalCalibrationCertificate, Real};

fn update(xml: &str) -> vanaheimr_dcc::Result<String> {
    let certificate = DigitalCalibrationCertificate::parse(xml)?;
    let first = &certificate.readings()[0];
    println!("{} = {} {}", certificate.identifier(), first.value(), first.unit());
    let bytes = first.to_dcc_mcbor()?;
    let restored = Real::from_dcc_mcbor(&bytes)?;
    certificate.with_reading(0, &restored)
}
```

- The parser borrows the input. `as_xml()` returns it unchanged. The typed
  view follows result data through nested lists to `dcc:quantity/si:real`.
  It supports a single named unit with an optional prefix and optional
  standard or expanded univariate uncertainty. Unsupported result payloads
  return errors. Other sections remain in the original XML.
- `with_reading` replaces one real subtree in an unsigned document. A detected
  XMLDSig signature blocks editing. Detection provides no authentication.
  Validate the input and any modified certificate separately against the PTB XSD.
- `parse_with_limits` bounds XML bytes, nodes, depth and readings. The parser
  works offline. DTD entity declarations are disabled.
- [MetrologicalCBOR.RS](https://github.com/Vanaheimr/MetrologicalCBOR.RS)
  handles deterministic measurement tag 44252. Decimal scale survives the
  binary exchange. `Real::value()` preserves the XML sign and
  `Real::is_negative_zero()` distinguishes the two zeros. The underlying
  numeric measurement compares them equally. For a negative zero,
  `to_dcc_mcbor()` uses the mCBOR-DCC real map with text such as `"-0.00"`
  (0–28 decimal places). The tag-only `to_mcbor()` rejects such readings
  because an integer coefficient cannot carry the sign.

## Propagate uncertainty

```rust
use vanaheimr_dcc::{gum::DccGum, parse_decimal as d};

fn main() -> vanaheimr_dcc::Result<()> {
    let model = DccGum::from_correlations(
        &[d("2")?, d("3")?],
        &[vec![d("1")?, d("0.5")?], vec![d("0.5")?, d("1")?]],
    )?;
    let difference = model.propagate(&[d("1")?, d("-1")?], &d("2")?)?;
    assert_eq!(difference.variance.to_string(), "7");
    Ok(())
}
```

`DccGum` checks symmetry and positive semidefiniteness, including singular
inputs. Supply a covariance directly or combine standard uncertainties with
a correlation matrix. `from_covariance_with_units` also checks simple unit
products. Sensitivities must already use the covariance coordinates.
`propagate_many` returns the full output covariance for a Jacobian.
Integer arithmetic keeps moments exact and rounds standard and expanded
uncertainties independently to 130 fractional places. Inputs are limited to
64 coordinates, 64 outputs, 29 coefficient digits and 28 fractional places.

## Development

Use stable Rust with Cargo, rustfmt and Clippy. Cargo fetches a pinned
MetrologicalCBOR.RS Git revision on the first build.

CI uses the committed lockfile. Nightly runs at 03:29 UTC and can also be
started manually. It tests the minimum Rust version declared in `Cargo.toml`
with locked dependencies on Linux. On Linux and Windows it also tests stable
Rust against MetrologicalCBOR.RS `master` and the latest compatible registry
dependencies. Those jobs run debug and release tests and check the API docs.
Dependency changes stay in the temporary workflow checkout.

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --release --locked
```

The [conformance suite](https://github.com/Vanaheimr/DCCConformanceTests)
compares XML, binary measurements and GUM results with independent references.
Full schema validation, additional D-SI quantity types, whole-document
mCBOR-DCC, XMLDSig and COSE verification, Monte Carlo propagation and
conformity decisions remain future work.

Licensed under Apache-2.0.
