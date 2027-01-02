# Digital Calibration Certificates for Rust

[![CI](https://github.com/Vanaheimr/DCC.RS/actions/workflows/ci.yml/badge.svg)](https://github.com/Vanaheimr/DCC.RS/actions/workflows/ci.yml)
[![Nightly](https://github.com/Vanaheimr/DCC.RS/actions/workflows/nightly.yml/badge.svg)](https://github.com/Vanaheimr/DCC.RS/actions/workflows/nightly.yml)
[![Conformance CI](https://img.shields.io/github/actions/workflow/status/Vanaheimr/DCCConformanceTests/ci.yml?branch=master&label=Conformance%20CI)](https://github.com/Vanaheimr/DCCConformanceTests/actions/workflows/ci.yml)

A native Rust port of selected [DCC.NET](https://github.com/Vanaheimr/DCC.NET)
and [DCC.TS](https://github.com/Vanaheimr/DCC.TS) features for PTB **DCC 3.4.0-rc.4**
and **D-SI 2.3.0**. Validate certificates offline, read and write all four
DCC rings, exchange complete mCBOR-DCC payloads and propagate correlated
inputs with first-order GUM and scalar or joint Monte Carlo simulation.

## WebAssembly

Build the browser module with Node.js 26, stable Rust, rustup, curl and tar.
The installer adds `wasm32-unknown-unknown` and verifies wasm-bindgen 0.2.132
against pinned SHA-256 digests on x64 Linux and Windows. On other platforms
provide that CLI on PATH or set `WASM_BINDGEN` to its absolute path.

```sh
node scripts/build-wasm.mjs --install
node scripts/test-wasm.mjs
```

Serve `target/browser/` over HTTP with `application/wasm` for the binary.
The generated TypeScript declarations describe the browser API.

```js
import init, * as dcc from './dcc.js';
await init();
dcc.validateXml(xml);
const semantic = JSON.parse(dcc.validateSchematron(xml));
const canonical = dcc.decodeMcbor(dcc.encodeMcbor(xml));
```

Verify signatures on the original input. `verifyXml` and `verifyCose` use
embedded keys and return JSON with separate integrity and trust results.
`previewCose` provides an unauthenticated preview after integrity checks.
Supply an independent DER SPKI to `new dcc.TrustedKey(algorithm, spki)`
for authenticated verification and `openCose`. Use `new dcc.Signer(algorithm)`
for ephemeral keys on a secure origin with browser randomness. Release both
handles with `.free()` in a finally block. The browser surface covers
validation, document codecs, signatures and Monte Carlo simulation.
First-order GUM, budgets, calibration and MPE also run in WebAssembly.
Scalar and joint decisions, joint risk estimation and DCC statement checks run on both targets.

## Assess signed documents

Use `signatures::assessment::{assess_xml, assess_cose}` for a detailed
`Verdict`. Both accept `signatures::Options` and `Validation::default()`.
The schema and the local Schematron profile are evaluated by default.
`integrity` distinguishes missing key material, unsigned documents and
invalid signatures. Each signer records its matching pin index.
`authenticated` requires independent trust. `all_valid()` combines
integrity, family policy and requested checks. Only `accepted()` requires
trust and complete positive domain evidence. This does not decide whether
the instrument meets its calibration tolerances.

With `assessment-json` or WebAssembly, supply SPKIs as base64 DER and pass
the settings separately from the original document. The example uses an
independently obtained P-256 public key.

```js
const settings = JSON.stringify({
    keys: [{ algorithm: 'p256', spki: trustedSpkiBase64 }],
    policy: 'RequireAllPresentValid',
    schema: true,
    schematron: true,
    maxSignatures: 4,
    maxKeyAttempts: 16,
});
const xmlVerdict = JSON.parse(dcc.assessXml(xml, settings));
const coseVerdict = JSON.parse(dcc.assessCose(envelopeBytes, externalAad, settings));
```

Omitting pins defaults to an empty list. Explicit `embedded: true` allows
integrity checks with embedded keys only when `keys` is absent. Empty pins
never fall back to embedded material. `RequireHybrid` and `RequirePostQuantum`
apply after successful integrity verification. `schematron: true` implies
XSD validation. A valid signature may authenticate a schema-invalid document.

`inspectDocument(bytes, format, settings)` accepts `xml`, `mcbor` and `auto`.
Auto inspection includes untrusted COSE payloads. It grants no trust.
Use `openCose` for authenticated release. The JSON interfaces allow lowering
these inclusive budgets, subject to Rust's additional byte and DOM ceilings.

| Scope | Settings |
| --- | --- |
| Source XML or each embedded XML signature | `maxInputLength` in UTF-16 code units, `maxXmlDepth`, `maxElements`, `maxAttributesPerElement` including namespace declarations |
| CBOR envelope, protected headers and attached payload | `maxInputBytes`, `maxCborDepth`, `maxItems`, `maxStringBytes`, `maxMapPairs`, `maxArrayItems` |
| Signature lists and verification | `maxSignatures`, `maxKeyAttempts` shared across signers |
| Simulation and sampled risk | `maxTrials`, `maxValues` |

A budget violation returns an error. `Error::limit_code()` and the prefix of
the Wasm error message identify `ERR_XML_LIMIT_EXCEEDED`, `ERR_MCBOR_LIMIT_EXCEEDED`,
`ERR_SIGNATURE_LIMIT_EXCEEDED` or `ERR_METROLOGY_LIMIT_EXCEEDED`.

## Check semantics and issue decisions

`schematron::validate(xml)` evaluates the fixed [local profile](schemas/dcc-3.4.0-rc.4.sch)
offline. The 98 rule definitions supply messages, roles and code lists.
Native Rust predicates produce findings with namespace-qualified paths.
Use `Document::validate_schematron()` for the original XML of a parsed
certificate. Check XSD validity, signature trust and the decision separately.
An inconclusive covariance check produces a warning. A resource limit
returns an error. This API supports the bundled profile only.

```rust
use vanaheimr_dcc::{decision::{Bounds, DecisionRule, Guard, Mode, Status}, parse_decimal as d, Result};

fn example() -> Result<()> {
    let bounds = Bounds::new(Some(&d("-1")?), Some(&d("1")?))?;
    let rule = DecisionRule::new(Mode::NonBinary, r"\volt", bounds, Guard::Expanded(d("0.5")?))?;
    assert_eq!(rule.decide(&d("0.8")?, r"\volt", Some(&d("0.4")?))?, Status::ConditionalPass);
    Ok(())
}
# example().unwrap();
```

`DecisionRule::statement` builds a scalar or ordered list statement for
identified real quantities. `JointRule::statement` gives one binary result
for an entire box or ellipsoid, including singular shapes. Both use the
GUM input grid of up to 28 fractional digits. Expanded guards retain exact
products. Recompute from the agreed rule and independently selected
quantities, then use `decision::matches_statement` to check the convention,
ordered references, status values and list shape. The conventions
`DCC-Decision/1` and `DCC-Joint/1` belong to the interoperability profile.
Use `decision::ConformityRule` for probabilities and risk estimation.

### Decisions in WebAssembly

Supply rules separately from the certificate. Pass decimal quantities as
strings. The following example assumes an initialized module and an
unsigned draft containing identified real quantities in volts.

```js
const rule = JSON.stringify({
    mode: 'nonBinary', unit: '\\volt', tolerance: { upper: '1' }, multiplier: '0.5',
});
const status = dcc.decide(rule, '0.8', '\\volt', '0.4'); // conditionalPass
const issued = dcc.issueStatements(draftXml, rule);
const xmlReport = JSON.parse(dcc.checkStatements(issued, rule));
const binaryReport = JSON.parse(dcc.checkMcborStatements(dcc.encodeMcbor(issued), rule));
```

Choose `binary`, `nonBinary`, `passOnly` or `failOnly`. Each interval has
a `lower` or `upper` endpoint or both. For simple acceptance omit the guard.
Otherwise supply exactly one of `acceptance` (an interval), `guard` (a fixed
width) or `multiplier` (a multiple of expanded uncertainty).

```js
const axes = [{ lower: '-1', upper: '1' }, { lower: '-1', upper: '1' }];
const joint = {
    units: ['\\volt', '\\ampere'], tolerance: { box: axes },
    acceptance: { center: ['0','0'], shape: [['1','0'],['0','1']], radius: '1' },
    individual: axes,
};
const point = ['0.8','0.8'];
const verdict = JSON.parse(dcc.decideJoint(JSON.stringify(joint), JSON.stringify(point)));
// Inside tolerance, outside the acceptance disk.
const estimate = JSON.parse(dcc.assessJoint(JSON.stringify({
    ...joint, kind: 'samples', measured: point, minimum: '0.95',
    samples: [point, ['1.1','0'], ['0','0']],
})));
```

For a multivariate certificate pass `JSON.stringify({ joint })` as the
statement rule. The aggregate statement comes first, then one binary
statement per axis. The profile uses all result data entries in document
order and requires each to be an identified scalar D-SI real. Issuance
refuses signed documents and existing statements. Checking leaves signed
input untouched. Inspect `consistent` independently of XSD validity
(`valid`), Schematron error codes (`errors`) and signature verification.
Schema rejections return `rejected` and diagnostics. Missing statements,
unsupported data and invalid rules raise errors.

`assessJoint` counts whole sample rows. The probability test uses the
exact hit count. For global risks supply `kind: 'pairs'` with `pairs` of
property and indication vectors. Seeded simulations use `trials`, a
decimal integer string `seed` and `means`. Use `normal` with `covariance`
and a matching unit matrix `products`, or `correlated` with `u` and
`correlations`. Both require `measured` and `minimum`. For `process`,
supply process covariance, `products`, error covariance `errors` and
optional `bias`. The usual `maxTrials` and `maxValues` limits apply.
Native callers can use the same JSON interface under `assessment-json`.

## Validate and edit a complete certificate

Use `schema::validate(xml)` for XSD validation alone. `Document::parse`
also builds the typed certificate. The embedded DCC, D-SI and XMLDSig
schemas and their validation automata are prepared once per thread. Each
document gets its own validation runtime, identifiers and diagnostics.
Instance schema hints never trigger
network or filesystem access. XML byte, node and depth limits apply before
validation. Schema errors include the instance path when available.

```rust
use vanaheimr_dcc::{Document, Result};

fn update_identifier(xml: &str, id: &str) -> Result<String> {
    let doc = Document::parse(xml)?;
    let mut body = doc.into_unsigned()?;
    body.administrative_data.core_data.unique_identifier = id.to_owned();
    body.to_canonical_xml()
}
```

`Certificate::new` takes the two required rings. The [build script](build.rs)
derives 67 owned record types from [dcc.xsd](schemas/dcc.xsd). Named fields
cover the report title, administrative data, results, comment and attachment.
Repeated mixed choices such as `model::DataEntry` retain their order.
Simple values use lexical strings to preserve scale, leading zeros and dates.
Use `SiContent::quantity()` for typed D-SI access and `SiContent::from_quantity`
to replace a field. A schema-valid list can still have inconsistent columns.
The point projection applies its own limits and metrological checks.

Drafts can be incomplete. Serialization checks the complete result against
the XSD, including choices, IDs and attachment encoding. The
[canonical DCC-XML profile](https://github.com/Vanaheimr/DCCConformanceTests/blob/master/docs/MCBOR-DCC.md#5-canonical-dcc-xml-profile--xmldsig-transport)
orders administrative fields and preserves signature blocks verbatim.
`Document::as_xml()` returns the exact input. The canonical writer accepts
the .NET declaration with lowercase `utf-8` and emits `UTF-8`. Any other
change to signed XML makes `to_canonical_xml()` fail. Signed documents
cannot be edited through `into_unsigned()`. XSD checks only the signature
structure. It establishes neither cryptographic validity nor trust.

## D-SI result quantities

Use `DigitalCalibrationCertificate::parse_quantities` for rich measurements.
It follows `dcc:result/dcc:data` through nested DCC lists. Each D-SI result
is decoded into a `dsi::Quantity`. `to_xml()` regenerates those subtrees from
typed data while retaining the surrounding DCC. `with_quantity` replaces
only the selected subtree. Both operations reject signed certificates.

```rust
use vanaheimr_dcc::{DigitalCalibrationCertificate as Certificate, dsi::{Quantity, Uncertainty}};

fn update(xml: &str) -> vanaheimr_dcc::Result<String> {
    let doc = Certificate::parse_quantities(xml)?;
    let u = Uncertainty::expanded("0.0040", "2", "0.95")?;
    let reading = Quantity::real("-0.000", r"\volt", Some(u))?;
    doc.with_quantity(0, &reading)
}
```

- `Quantity::parse` reads standalone fragments. `Quantity::Measurement`
  covers real and complex values, constants, intervals and compact XML lists.
  `Measurement::point` selects individual rows and resolves shared columns.
- `Quantity::Series` retains explicit rows and list defaults. `Series::row`
  applies local overrides without duplicating inherited XML fields. A point's
  individual uncertainty and the series' joint uncertainty remain separate.
- `Quantity::List` and `Quantity::Hybrid` retain order and nesting. Metadata
  includes QUDT/SIDF references, time literals, labels and significant digits.
- `dsi::Estimate` represents standard and expanded uncertainty, coverage
  intervals, dependencies, and rectangular or ellipsoidal regions. Matrices
  store columns in document order. `Matrix::get(row, column)` resolves the
  value and unit. Parsing preserves legacy names and does not check positive
  semidefiniteness or establish metrological validity.
- `dsi::Number` stores the original spelling, including signed zero and
  scientific notation. `decimal()` returns an exact finite value when present.
  NaN is a separate token and INF is reserved for degrees of freedom.
- `dsi::Unit` preserves opaque unit text. `factors()` recognizes products of
  supported named units with prefixes and integer powers. `convert` changes
  prefixes on matching factors without floating point or implicit rounding.

```rust
use vanaheimr_dcc::dsi::{Quantity, Unit};

fn main() -> vanaheimr_dcc::Result<()> {
    let q = Quantity::parse(r#"<si:realListXMLList xmlns:si="https://ptb.de/si">
        <si:valueXMLList>1.200 -0.00</si:valueXMLList>
        <si:unitXMLList>\milli\volt</si:unitXMLList>
    </si:realListXMLList>"#)?;
    let Quantity::Measurement(table) = q else { unreachable!() };
    let p = table.point(1).unwrap();
    let volts: Unit = r"\volt".parse()?;
    assert_eq!(p.unit.convert(p.first, &volts)?.as_str(), "-0.00000");
    Ok(())
}
```

`parse_quantities_with_limits` counts all points in all representations,
including compact lists. The defaults are 8 MiB XML, 100,000 nodes, depth
128, 128 attributes per element and 10,000 points. D-SI numeric tokens are limited to 2,048 bytes and
the decimal library's mantissa and exponent bounds. This lightweight projection
reads D-SI result payloads. Use `Document::parse` to validate all sections.

## Read and replace a scalar measurement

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

- The scalar parser borrows the input. `as_xml()` returns it unchanged. The typed
  view follows result data through nested lists to `dcc:quantity/si:real`.
  It supports named units, reversible products and rational powers with optional
  standard or expanded univariate uncertainty. Unsupported result payloads
  return errors. Other sections remain in the original XML.
- `with_reading` replaces one real subtree in an unsigned document. A detected
  XMLDSig signature blocks editing. Detection provides no authentication.
  Use `schema::validate` to check the input and modified certificate.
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

## Exchange mCBOR-DCC v1

```rust
use vanaheimr_dcc::{mcbor::McborDocument, Document, Result};

fn exchange(xml: &str) -> Result<Vec<u8>> {
    let original = Document::parse(xml)?;
    let bytes = original.to_mcbor()?;
    let restored = McborDocument::from_mcbor(&bytes)?;
    assert_eq!(restored.to_mcbor()?, bytes);
    Ok(bytes)
}
```

The [binary profile](https://github.com/Vanaheimr/DCCConformanceTests/blob/master/docs/MCBOR-DCC.md)
uses self-described CBOR (tag 55799). The typed model maps all four rings,
including ordered choices, extension nodes, D-SI columns and attachments.
MetrologicalCBOR.RS handles deterministic CBOR and measurement tag 44252.
An extended map preserves metadata, scientific scale and negative zero when
the measurement tag alone cannot represent them.

`McborDocument::parse_auto` accepts UTF-8 XML or a complete payload.
`from_mcbor_with_options` applies CBOR limits, XML bounds and a signature
count limit. Decoding validates the reconstructed XML offline once, then
checks both canonical XML and deterministic CBOR byte for byte. The immutable
document can emit those same bytes without re-running XSD validation. Output
limits still apply. Edited drafts must pass validation again. Use
`Certificate::from_mcbor` and `Certificate::to_mcbor` for editable unsigned
certificates. XMLDSig blocks travel as opaque XML. Encoding rejects changes
to signed XML. Verification, trust decisions and COSE envelopes are separate.

## Sign and verify certificates

The `signatures` module supports enveloped XMLDSig and attached
`COSE_Sign` (tag 98). Import a public key from a trusted source with
`VerificationKey::from_spki` or pin the public part of a locally generated key.

```rust
use vanaheimr_dcc::{Document, Result, signatures::{cose, xml, Options, SigningKey, Trust}};

fn exchange(input: &str) -> Result<()> {
    let signer = SigningKey::generate("ed25519".parse()?)?;
    let pins = [signer.verification_key().clone()];
    let options = Options { trust: Trust::Pinned(&pins), ..Default::default() };

    let signed = xml::sign(input, &signer, false)?;
    let report = xml::verify(&signed, options)?;
    assert!(report.valid() && report.authenticated);

    let payload = Document::parse(input)?.to_mcbor()?;
    let signed = cose::sign(&payload, &signer, Default::default())?;
    let (_, original) = cose::open(&signed, &[], options)?;
    assert_eq!(original, payload);
    Ok(())
}
```

Verification defaults to an empty pin set. `Trust::Embedded` explicitly
checks integrity with the supplied document's key. It never authenticates
the sender. `Report::valid()` combines integrity, family policy and XSD
validity. Check `authenticated` independently. No metrological assessment
is implied. `cose::open` releases only authenticated payloads.

XML signing uses exclusive canonicalization without comments, a single
whole-document reference and either the enveloped transform or a fixed
XPath Filter 2 subtraction. Pass `true` to `xml::sign` for every signer
when co-signing. COSE uses the exact protected headers, payload and
external AAD. Use `cose::append` for another signer. Verify prior signatures
separately before relying on them. Neither format authenticates an inner
signature implicitly.

`Algorithm::ALL` lists 59 profiles. They cover ECDSA, EdDSA, RSA, ML-DSA,
SLH-DSA, their NIST prehash variants and 18 RFC 10073 composites.
`Policy::Hybrid` requires both a traditional and a post-quantum component.
The [COSE.RS](https://github.com/Vanaheimr/COSE.RS) dependency provides
COSE structures, certificate parsing, ECDSA, EdDSA and ML-DSA primitives.
RustCrypto RSA and the FIPS 204 and 205 crates supply the other primitives.
DCC.RS binds them to the DCC profile and composite identifiers.

COSE supports protected leaf-first `x5chain` or a signed leaf thumbprint
(`x5t`) with an unprotected chain. `Trust::Certificates` pins exact leaf DER.
The caller must validate certificate paths, usage, time and revocation.
HashML-DSA rejects certificate headers. XML embedded keys use
`dsig11:DEREncodedKeyValue`. Use a sufficiently large thread stack for
post-quantum operations, especially in debug builds. The conformance
adapter uses 32 MiB.

## Exchange private signing keys

Native builds import and export all 59 signing profiles in the PKCS#8
encodings shared with DCC.NET and DCC.TS. Each atomic composite has one
profile-specific identifier and one private payload. Exchange the two keys
of a dual signature separately. RSA hash and padding profiles share a key
identifier, so select the intended signature profile explicitly.

```rust
use vanaheimr_dcc::{Result, signatures::SigningKey};

fn roundtrip(password: &str) -> Result<()> {
    let algorithm = "ed25519".parse()?;
    let original = SigningKey::generate(algorithm)?;
    let pem = original.to_encrypted_pkcs8_pem(password)?;
    let imported = SigningKey::from_encrypted_pkcs8_pem(algorithm, &pem, password)?;
    assert_eq!(original.verification_key().spki(), imported.verification_key().spki());
    Ok(())
}
```

Encrypted PEM uses PBES2 with AES-256-CBC, a fresh salt and IV, and
PBKDF2-HMAC-SHA256 with 600,000 iterations by default. Supply a nonempty
UTF-8 password. Authenticate the sender separately and compare the derived
public SPKI with a trusted pin. Password decryption alone establishes no trust.

`SigningKey::from_pkcs8_der` and `to_pkcs8_der` handle unencrypted DER.
The importer checks the profile, derives the public key and requires the
canonical encoding. It accepts up to 4,096 bytes of plaintext DER, 8,192
bytes of encrypted PEM and 10,000,000 PBKDF2 iterations. Exported documents
are cleared on drop. Clear caller-owned passwords and input buffers too.
### Encrypted exchange in WebAssembly

The `Signer` binding shares the native PKCS#8 profile and limits above.
Ordinary `new dcc.Signer(id)` and imported handles have no private export.
Opt into encrypted PEM export when generating a transfer key. The JS
binding has no plaintext export. Here `password` comes from the caller.

```js
const sender = dcc.Signer.generateExportable('ed25519');
try {
    const pin = sender.spki();
    const pem = sender.exportEncryptedPkcs8PrivateKeyPem(password);
    const receiver = dcc.Signer.importEncryptedPkcs8PrivateKeyPem('ed25519', pem, password);
    try {
        const restored = receiver.spki();
        if (pin.length !== restored.length || pin.some((b, i) => b !== restored[i]))
            throw Error('Unexpected public key');
        const signed = receiver.signXml(xml);
        const trusted = new dcc.TrustedKey('ed25519', pin);
        try {
            const result = JSON.parse(trusted.verifyXml(signed));
            if (!result.valid || !result.authenticated) throw Error('Unverified transfer');
        } finally { trusted.free(); }
    } finally { receiver.free(); }
} finally { sender.free(); }
```

For dual signatures, call `coSignXml` for both signers, passing the first
result to the second. Use `signCose` followed by `appendCose` with identical
external AAD. Verify the complete result with both pins and `RequireHybrid`.
The append operation does not establish trust in prior signatures.

The synchronous password KDF and signature calls can be slow. Use a
dedicated worker, discard handles in `finally` and terminate the worker
after use. Export restrictions are API behavior. The Wasm heap is accessible
to code in the same execution context, and JavaScript strings cannot be
reliably scrubbed. Never log passwords, PEM or key material.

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

## Coverage factors and uncertainty budgets

Use `gum::DccGum::budget` with a fixed factor or `budget_for_probability`
with one `Degrees` per input. Each input receives half of each incident
covariance cross term. Its allocated fraction can be negative, or undefined
when variance cancels. The probability path requires positive variance
and independent active contributions when any active variance is estimated.
The Welch–Satterthwaite denominator stays rational through selection of the
integer table row. Only the displayed degrees are rounded.

`gum::student_factor` and WebAssembly `studentFactor` return the two-sided
central Student-t factor at 16 fractional places. The supported probability
range is [10⁻¹², 1 − 10⁻¹²]. Supply degrees in [1, 10²⁸] or use
`Degrees::Infinite` (JSON string `"INF"`) for the normal limit.

```rust
use vanaheimr_dcc::{gum::{DccGum, Degrees}, parse_decimal as d};
# fn example() -> vanaheimr_dcc::Result<()> {
let g = DccGum::from_covariance(&[vec![d("1")?, d("0")?], vec![d("0")?, d("4")?]])?;
let budget = g.budget_for_probability(
    &[d("1")?, d("-1")?],
    &[Degrees::Finite(d("10")?), Degrees::Finite(d("20")?)],
    &d("0.95")?,
)?;
assert_eq!(budget.result.coverage_factor.to_string(), "2.0518305164802856");
# Ok(())
# }
# example().unwrap();
```

`dsi::Matrix` reads and writes covariance columns in structured or compact
XML. Its `gum()` method checks the unit products, dimensions, symmetry and
positive semidefiniteness. Use a single Jacobian row for a budget and
one or more rows for ordinary propagation.

## Calibration curves and maximum permissible errors

`calibration::CalibrationCurve::new` pairs equal-length reference and
indication vectors, converts prefixes and sorts by indication. Duplicate
indications are invalid. `evaluate` linearly interpolates the correction and
standard uncertainty. It combines independent live uncertainty in quadrature.
Extrapolation requires explicit opt-in. `evaluate_correlated` accepts a
correlation matrix ordered by sorted correction points followed by the live
reading. It uses the right-hand reference slope at an interior knot.
Interpolation uses 96 decimal places internally. Results use the live prefix.

`calibration::Mpe::check` compares a live reading directly with a reference
in the reference prefix. `check_evaluation` uses the curve result and its
uncertainty. The limit is the larger of the absolute floor and the relative
percentage of the absolute reference. Guarding subtracts expanded uncertainty.
A negative remaining limit rejects even zero error.

```js
const model = JSON.parse(dcc.propagateGum(JSON.stringify({
    covariance: [["1", "0"], ["0", "4"]], jacobian: [["1", "-1"]],
    budget: { degrees: ["10", "20"], probability: "0.95" }, format: "compact"
})));
const observation = JSON.parse(dcc.calibrate(JSON.stringify({
    reference: ["(100 ±0.02) V, k=2", "(300 ±0.06) V, k=2"],
    indicated: ["100.10 V", "300.30 V"], live: "200.20 V",
    percent: "0.1", guarded: true, format: "structured"
})));
```

The optional native feature `assessment-json` exposes `propagate_gum` and
`calibrate` with the same JSON protocol. A requested format adds a covariance
fragment (`xml`) or a curve `transfer` with two D-SI tables and the live and
corrected mCBOR readings. Pass the transfer in place of the input readings,
together with the same decision options. Use structured tables for rows
with different uncertainty kinds.

## GUM validation and conformity assessment

`GumResult::validate_with_monte_carlo` accepts a scalar estimate, adaptive
options, coverage, interval and a model callback. For JCGM 101 section 8
it tests stability at δ/5 and endpoint agreement at δ. The result retains
the simulation and comparison even if the budget runs out. In that case
`ValidationStatus::Inconclusive` takes precedence over endpoint agreement.
`monte_carlo::compare_intervals` accepts an expanded and an empirical D-SI
quantity with matching units and coverage probabilities. It reports only
endpoint agreement because the XML contains no batch history.

`decision::ConformityRule` implements scalar JCGM 106 assessment. Supply
inclusive tolerance bounds and optionally acceptance bounds or a signed
guard. Use `normal`, `uniform` or `samples` for a posterior, or `interval`
for bounds without an assumed density. Only the specific consumer risk
applies on acceptance and only the producer risk on rejection. For global
risks use paired property and indication samples or `global_normal` with
independent additive measurement error and optional bias. It integrates
over the standardized process on [−12, 12] using 16-point Gauss–Legendre
quadrature and reports probabilities to 18 decimal places.

WebAssembly exports `validateGum(settings, model)` and
`assessConformity(settings)`. Both exchange JSON strings. The optional
native feature `assessment-json` exposes the same protocol in `assessment`.
Use decimal strings for quantities and integer counts for budgets.

```js
const validation = JSON.parse(dcc.validateGum(JSON.stringify({
    estimate: "0", inputU: "1", sensitivity: "1", k: "1.96",
    probability: ".95", digits: 1, interval: "symmetric", maxBatches: 5,
    unit: "\\volt", capture: true
}), () => random.normal("0", "1")));
const risk = JSON.parse(dcc.assessConformity(JSON.stringify({
    kind: "normal", tolerance: { upper: "1" }, guard: ".2",
    measured: ".8", u: ".1"
})));
```

Here `random` is a `dcc.MonteCarloSampler` as in the example below. For
correlated inputs replace `inputU` and `sensitivity` with `covariance`
and `sensitivities`. With `capture: true`, pass the resulting `gumXml`,
`xml` and `digits` alone to compare the exported intervals. The callback
is unused in that mode. See [the bindings](src/assessment.rs) and
[Wasm examples](scripts/test-wasm.mjs) for the other input shapes.

## Monte Carlo propagation

The [simulation module](src/monte_carlo/mod.rs) accepts exact decimal
samples or a model closure. The caller supplies the model, distributions,
coordinate units and seed. Evaluate all outputs of one trial together.

```rust
use vanaheimr_dcc::{monte_carlo::*, parse_decimal as d, Result};

fn example() -> Result<()> {
    let c = Coverage::new(d("0.95")?)?;
    let mut random = Sampler::new(42);
    let (a, b) = (d("-1")?, d("1")?);
    let scalar = propagate(4096, &c, Interval::Shortest, || {
        let x = random.rectangular(&a, &b)?;
        multiply(&x, &x)
    })?;
    let xml = scalar.to_dsi(r"\one")?.to_xml();
    assert!(xml.contains("coverageIntervalMU"));
    let joint = propagate_many(4096, &c, Region::Ellipsoidal, || {
        let x = random.triangular(&a, &b)?;
        Ok(vec![x.clone(), multiply(&x, &x)?])
    })?;
    assert_eq!(joint.rank, 2);
    Ok(())
}
example().unwrap();
```

- JCGM 101 scalar runs use `summarize`, `propagate` or `adaptive`. Symmetric
  and shortest intervals use sample order statistics. Tied shortest
  intervals select the first one. Adaptive runs monitor the mean, standard
  uncertainty and both endpoints from at least two batches.
- JCGM 102 vector runs use `summarize_many`, `propagate_many` or
  `adaptive_many`. Covariance and rank use integer moments. Constant
  coordinates have undefined correlations. Rectangles use the largest
  marginal distance and ellipsoids use the Mahalanobis norm on the
  sample support. Boundary ties count in full. `smallest_region` builds
  a sparse histogram approximation. Joint adaptive runs require at least
  eleven batches and monitor means, uncertainties, the largest correlation
  eigenvalue and the coverage factor. Singular results cannot converge.
- Set `Adaptive { max_batches, digits }` with one or two significant digits.
  Inspect `converged` before using a pooled result. Each batch contains
  `max(10000, ceil(100/(1-p)))` trials. The default budget allows one million
  trials, two million scalar outputs and at most 64 coordinates. The entire
  requested adaptive budget must fit. Fixed trial counts do not guarantee
  the precision required by a particular measurement.
- SplitMix64, 24-place uniform and normal draws and the chosen rounding
  conventions define the reproducible interoperability profile. Keep the
  same sampler across trials. `Gaussian::new` accepts a covariance matrix
  in the caller's coordinate units, including singular matrices.
  Inputs use at most 256 fractional places. Derived values must fit the
  decimal model. D-SI region export requires simple units, a representable
  positive semidefinite covariance and a coverage factor of at least one.

### Browser simulation

After WebAssembly initialization, use a synchronous callback returning
decimal text or a JSON array of decimal strings. Pass settings as JSON.
The result is JSON with decimal strings. Run large workloads in a worker.

```js
const random = new dcc.MonteCarloSampler(42n);
try {
    const scalar = JSON.parse(dcc.monteCarlo(
        JSON.stringify({ trials: 4096, probability: "0.95", interval: "shortest" }),
        () => random.triangular("-1", "1"),
    ));
    const joint = JSON.parse(dcc.monteCarloMany(
        JSON.stringify({ maxBatches: 12, digits: 2, region: "ellipsoidal" }),
        () => JSON.stringify([random.normal("0", "1"), random.normal("0", "1")]),
    ));
    console.log(scalar.lower, scalar.upper, joint.converged, joint.covariance);
} finally {
    random.free();
}
```

Use `samples` instead of a trial count to summarize an existing array.
Pass a placeholder callback in that mode. Scalar `unit` requests D-SI
`resultXml` and `capture: true` also exports ordered draws as `xml`.
Use `sampleXml` with its matching `unit` to recompute the statistics.
Joint `units` requests both `compactXml` and `structuredXml`. Set `bins`
with vector samples for histogram cells. `maxTrials` and `maxValues`
can lower the default limits. For correlated inputs, construct
`MonteCarloGaussian` with JSON texts for means and covariance, parse
`draw(random)` as JSON and release the object with `.free()`.

## Development

Use stable Rust with Cargo, rustfmt and Clippy. The lockfile records the
COSE.RS and MetrologicalCBOR.RS Git revisions. The direct CBOR dependency
shares its source with COSE.RS so both use the same CBOR value type.

CI uses the committed lockfile. Nightly runs at 03:29 UTC and can also be
started manually. It tests the minimum Rust version declared in `Cargo.toml`
with locked dependencies on Linux. On Linux and Windows it also tests stable
Rust against COSE.RS and MetrologicalCBOR.RS `master` and the latest compatible registry
dependencies. Those jobs run debug and release tests and check the API docs.
Dependency changes stay in the temporary workflow checkout.

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --release --locked
```

The [conformance suite](https://github.com/Vanaheimr/DCCConformanceTests)
compares XML, binary measurements, signatures and GUM results with independent references.
Monte Carlo cases include independent decimal and projection references.
Global process risks can be estimated from paired property and indication
samples. Scalar assessments also support the `global_normal` model.

The Rust implementation is licensed under Apache-2.0. The unmodified PTB
DCC and D-SI schemas retain their [LGPL v3](schemas/COPYING.LESSER) notices.
The [PTB XMLDSig schema](schemas/xmldsig-core-schema.xsd) includes its W3C
license notice.
