//! Deterministic attached COSE_Sign over the exact mCBOR-DCC bytes.
use super::{Algorithm, Checks, Options, Report, SigningKey};
use crate::{
    mcbor::{self, McborDocument},
    Error, Result,
};
use metrological_cbor::{decode_with_options, encode, CborValue as V};
use vanaheimr_cose::{
    asn1::{der_contents, DerCursor},
    CoseAlgorithm, CoseCertificateChain, CoseCertificateHash,
};
use vanaheimr_cose::{int_label as int, CoseHeaders, CoseParseLimits, CoseSign, CoseSignature};

const BAD: Error = Error::Invalid("COSE_Sign profile");

/// Signer metadata covered by the signature.
#[derive(Clone, Copy, Debug, Default)]
pub struct SignOptions<'a> {
    /// Optional protected key identifier. It is not a trust anchor.
    pub kid: Option<&'a [u8]>,
    /// Optional leaf-first DER chain. The default binding protects all certificates.
    pub certificates: &'a [&'a [u8]],
    /// Bind only the leaf with protected SHA-256 x5t and put the chain in unprotected headers.
    pub thumbprint: bool,
    /// External authenticated data supplied independently by both parties.
    pub aad: &'a [u8],
    /// Bounds for envelope and payload.
    pub limits: mcbor::Options,
}

fn body() -> Result<Vec<u8>> {
    Ok(encode(&V::Map(vec![(
        int(3),
        V::Text(mcbor::MEDIA_TYPE.into()),
    )]))?)
}
fn label(a: Algorithm) -> V {
    a.cose.map_or_else(|| V::Text(a.name().into()), int)
}
fn algorithm(value: &V, len: usize) -> Result<Algorithm> {
    if value == &int(-58) {
        return "mldsa44-ed25519-sha512".parse();
    }
    Algorithm::ALL
        .iter()
        .copied()
        .find(|&a| {
            label(a) == *value
                && match a.name() {
                    "ed25519" => len == 64,
                    "ed448" => len == 114,
                    _ => true,
                }
        })
        .ok_or(Error::Unsupported("COSE algorithm"))
}

fn deterministic(bytes: &[u8], limits: mcbor::Options) -> Result<V> {
    let v = decode_with_options(bytes, &limits.cbor, true)?;
    if encode(&v)? != bytes {
        return Err(BAD);
    }
    Ok(v)
}
fn parse(bytes: &[u8], limits: mcbor::Options) -> Result<CoseSign> {
    let object = envelope(bytes, limits)?;
    McborDocument::from_mcbor_with_options(object.payload.as_deref().ok_or(BAD)?, limits)?;
    Ok(object)
}

// Bound each nested decoder before COSE.RS interprets protected maps.
fn wire(bytes: &[u8], limits: mcbor::Options) -> Result<V> {
    let value = deterministic(bytes, limits)?;
    let V::Tag(98, inner) = &value else {
        return Err(BAD);
    };
    let V::Array(parts) = inner.as_ref() else {
        return Err(BAD);
    };
    let [V::Bytes(body), V::Map(_), V::Bytes(_), V::Array(slots)] = parts.as_slice() else {
        return Err(BAD);
    };
    if slots.len() > limits.signatures {
        return Err(Error::Limit("COSE signatures"));
    }
    if slots.is_empty() || !matches!(deterministic(body, limits)?, V::Map(_)) {
        return Err(BAD);
    }
    for slot in slots {
        let V::Array(fields) = slot else {
            return Err(BAD);
        };
        let [V::Bytes(header), V::Map(_), V::Bytes(_)] = fields.as_slice() else {
            return Err(BAD);
        };
        if !matches!(deterministic(header, limits)?, V::Map(_)) {
            return Err(BAD);
        }
    }
    Ok(value)
}

/// Decode an untrusted attached payload without checking any signatures.
/// This operation cannot establish authenticity or authorize use of the payload.
pub fn inspect_unverified(bytes: &[u8], limits: mcbor::Options) -> Result<McborDocument> {
    let V::Tag(_, inner) = wire(bytes, limits)? else {
        return Err(BAD);
    };
    let V::Array(parts) = *inner else {
        return Err(BAD);
    };
    let [V::Bytes(header), _, V::Bytes(payload), _] = parts.as_slice() else {
        return Err(BAD);
    };
    if header != &body()? {
        return Err(BAD);
    }
    McborDocument::from_mcbor_with_options(payload, limits)
}

pub(super) fn envelope(bytes: &[u8], limits: mcbor::Options) -> Result<CoseSign> {
    let value = wire(bytes, limits)?;
    let object = CoseSign::parse_cbor(
        &value,
        &CoseParseLimits {
            max_signatures: limits.signatures,
            ..Default::default()
        },
    )?;
    if !object.is_tagged
        || !object.unprotected_header.is_empty()
        || object.protected_header_bytes != body()?
        || object.signatures.is_empty()
    {
        return Err(BAD);
    }
    Ok(object)
}

struct Headers<'a> {
    algorithm: Algorithm,
    spki: Option<&'a [u8]>,
    leaf: Option<&'a [u8]>,
}

// COSE.RS parses the X.509 structure. Keep the original DER algorithm parameters
// and key bytes for the DCC profile and for exact SPKI matching.
fn certificate_key(leaf: &[u8]) -> Result<&[u8]> {
    let mut der = DerCursor::new(leaf, "certificate");
    let mut cert = der_contents(der.read_tag(0x30)?, "certificate");
    let mut tbs = der_contents(cert.read_tag(0x30)?, "TBSCertificate");
    tbs.read_optional(0xa0)?;
    tbs.read_tag(2)?;
    for _ in 0..4 {
        tbs.read_tag(0x30)?;
    }
    Ok(tbs.read_tag(0x30)?.encoded)
}

fn chain(value: &V) -> Result<(CoseCertificateChain, &[u8])> {
    let leaf = match value {
        V::Bytes(b) => b,
        V::Array(items) if (2..=8).contains(&items.len()) => match &items[0] {
            V::Bytes(b) => b,
            _ => return Err(BAD),
        },
        _ => return Err(BAD),
    };
    Ok((CoseCertificateChain::from_cbor(value)?, leaf))
}

fn headers(s: &CoseSignature) -> Result<Headers<'_>> {
    // The protected map was already checked by wire().
    let p = &s.protected_header;
    let u = &s.unprotected_header;
    let alg = algorithm(p.get_int(1).ok_or(BAD)?, s.signature.len())?;
    let kid = p.get_int(4);
    let protected = p.get_int(33);
    let unprotected = u.get_int(33);
    let hash = p.get_int(34);
    if alg.name().starts_with("hash-ml-dsa-")
        && (protected.is_some() || unprotected.is_some() || hash.is_some())
    {
        return Err(Error::Invalid("HashML-DSA x5chain (RFC 9881)"));
    }
    let hint = u.get(&V::Text("spki".into()));
    if kid.is_some_and(|v| !matches!(v, V::Bytes(_)))
        || p.len() != 1 + [kid, protected, hash].into_iter().flatten().count()
        || u.len() != [hint, unprotected].into_iter().flatten().count()
    {
        return Err(BAD);
    }
    let spki = match hint {
        Some(V::Bytes(b)) => Some(b.as_slice()),
        None => None,
        _ => return Err(BAD),
    };
    let value = match (protected, unprotected, hash) {
        (None, None, None) => {
            return Ok(Headers {
                algorithm: alg,
                spki,
                leaf: None,
            })
        }
        (Some(v), None, None) | (None, Some(v), Some(_)) => v,
        _ => return Err(BAD),
    };
    let (certs, leaf) = chain(value)?;
    if let Some(h) = hash {
        let thumb = CoseCertificateHash::from_cbor(h)?;
        if !matches!(
            thumb.algorithm,
            CoseAlgorithm::Sha256 | CoseAlgorithm::Sha384 | CoseAlgorithm::Sha512
        ) || !thumb.matches(certs.end_entity()).is_verified()
        {
            return Err(BAD);
        }
    }
    let actual = certificate_key(leaf)?;
    if spki.is_some_and(|hint| hint != actual) {
        return Err(BAD);
    }
    Ok(Headers {
        algorithm: alg,
        spki: Some(actual),
        leaf: Some(leaf),
    })
}

fn entry(payload: &[u8], key: &SigningKey, options: SignOptions<'_>) -> Result<CoseSignature> {
    let pk = key.verification_key();
    let mut fields = vec![(int(1), label(pk.algorithm()))];
    if let Some(kid) = options.kid {
        fields.push((int(4), V::Bytes(kid.to_vec())))
    }
    let mut extra = vec![(V::Text("spki".into()), V::Bytes(pk.spki().to_vec()))];
    if !options.certificates.is_empty() {
        if options.certificates.len() > 8 || pk.algorithm().name().starts_with("hash-ml-dsa-") {
            return Err(BAD);
        }
        let value = match options.certificates {
            [leaf] => V::Bytes(leaf.to_vec()),
            all => V::Array(all.iter().map(|der| V::Bytes(der.to_vec())).collect()),
        };
        let (certs, leaf) = chain(&value)?;
        if certificate_key(leaf)? != pk.spki() {
            return Err(BAD);
        }
        if options.thumbprint {
            fields.push((
                int(34),
                CoseCertificateHash::from_certificate(certs.end_entity(), CoseAlgorithm::Sha256)?
                    .to_cbor(),
            ));
            extra.push((int(33), value));
        } else {
            fields.push((int(33), value));
        }
    } else if options.thumbprint {
        return Err(BAD);
    }
    let protected = encode(&V::Map(fields))?;
    let unprotected = CoseHeaders::new(extra)?;
    let data = CoseSign::to_be_signed_bytes(&body()?, &protected, payload, Some(options.aad))?;
    Ok(CoseSignature::new(
        protected,
        Some(unprotected),
        key.sign(&data, &[])?,
    )?)
}
fn output(object: CoseSign, limits: mcbor::Options) -> Result<Vec<u8>> {
    // COSE.RS preserves insertion order. DCC requires deterministic map order,
    // including integer x5chain before the text SPKI hint in unprotected maps.
    let bytes = encode(&object.to_cbor())?;
    deterministic(&bytes, limits)?;
    Ok(bytes)
}

/// Sign canonical tag 55799 bytes without re-encoding the payload.
pub fn sign(payload: &[u8], key: &SigningKey, options: SignOptions<'_>) -> Result<Vec<u8>> {
    if options.limits.signatures == 0 {
        return Err(Error::Limit("COSE signatures"));
    }
    McborDocument::from_mcbor_with_options(payload, options.limits)?;
    let signature = entry(payload, key, options)?;
    output(
        CoseSign::new(body()?, None, Some(payload.to_vec()), vec![signature], true)?,
        options.limits,
    )
}
/// Append a signature preserving the previous entries. Does not authenticate prior signers.
pub fn append(bytes: &[u8], key: &SigningKey, options: SignOptions<'_>) -> Result<Vec<u8>> {
    let mut object = parse(bytes, options.limits)?;
    for s in &object.signatures {
        headers(s)?;
    }
    if object.signatures.len() >= options.limits.signatures {
        return Err(Error::Limit("COSE signatures"));
    }
    let payload = object.payload.as_deref().ok_or(BAD)?;
    object.signatures.push(entry(payload, key, options)?);
    output(object, options.limits)
}

/// Verify every signature using the original protected headers and attached payload.
/// Embedded XML signatures remain independent and require XMLDSig verification.
pub fn verify(bytes: &[u8], aad: &[u8], options: Options<'_>) -> Result<Report> {
    Ok(verify_inner(bytes, aad, options)?.0)
}

/// Return an authenticated payload only after every check including trust succeeds.
pub fn open(bytes: &[u8], aad: &[u8], options: Options<'_>) -> Result<(Report, Vec<u8>)> {
    let (report, payload) = verify_inner(bytes, aad, options)?;
    if !report.valid() || !report.authenticated {
        return Err(Error::Invalid("COSE authentication"));
    }
    Ok((report, payload))
}

pub(crate) fn verify_inner(
    bytes: &[u8],
    aad: &[u8],
    options: Options<'_>,
) -> Result<(Report, Vec<u8>)> {
    let object = parse(bytes, options.limits)?;
    let (checks, payload) = evidence(object, aad, options, false)?;
    Ok((checks.finish(true), payload))
}

pub(super) fn evidence<'a>(
    object: CoseSign,
    aad: &[u8],
    options: Options<'a>,
    assessment: bool,
) -> Result<(Checks<'a>, Vec<u8>)> {
    let payload = object.payload.as_deref().ok_or(BAD)?;
    let mut checks = Checks::new(options);
    for s in &object.signatures {
        let h = headers(s)?;
        if assessment && h.spki.is_none() && matches!(options.trust, super::Trust::Embedded) {
            checks.unavailable(h.algorithm);
            continue;
        }
        let data = CoseSign::to_be_signed_bytes(
            &object.protected_header_bytes,
            &s.protected_header_bytes,
            payload,
            Some(aad),
        )?;
        checks.check(h.algorithm, &data, &s.signature, h.spki, h.leaf, true)?;
    }
    Ok((checks, object.payload.ok_or(BAD)?))
}
