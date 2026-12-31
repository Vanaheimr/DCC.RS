#[cfg(not(target_arch = "wasm32"))]
mod private;

use super::{
    algorithm::{Hash, Kind::*, Traditional},
    pq,
    traditional::{random, Secret},
    Algorithm,
};
use crate::{Error, Result};
use der::{
    asn1::{AnyRef, BitStringRef, ObjectIdentifier},
    Decode, Encode,
};
use spki::{AlgorithmIdentifierRef, SubjectPublicKeyInfoRef};
use vanaheimr_cose::{eddsa::eddsa_public_key_for, mldsa::*};
use zeroize::Zeroizing;

const BAD: Error = Error::Invalid("signature key or context");
fn spki(a: Algorithm, raw: &[u8]) -> der::Result<Vec<u8>> {
    let params;
    let parameters = match a.kind {
        Classic(Traditional::Ec(c)) => {
            params =
                ObjectIdentifier::new_unwrap(c.oid().expect("registered EC curve")).to_der()?;
            Some(AnyRef::from_der(&params)?)
        }
        Classic(Traditional::Rsa(..)) => Some(AnyRef::NULL),
        _ => None,
    };
    let algorithm = AlgorithmIdentifierRef {
        oid: ObjectIdentifier::new_unwrap(a.oid),
        parameters,
    };
    SubjectPublicKeyInfoRef {
        algorithm,
        subject_public_key: BitStringRef::from_bytes(raw)?,
    }
    .to_der()
}

fn representative(domain: &[u8], msg: &[u8], ctx: &[u8]) -> Result<Vec<u8>> {
    let len = u8::try_from(ctx.len()).map_err(|_| BAD)?;
    let digest = if domain.ends_with(b"SHAKE256") {
        pq::shake256(msg)
    } else if domain.ends_with(b"SHA256") {
        Hash::H256.digest(msg)
    } else {
        Hash::H512.digest(msg)
    };
    Ok([
        b"CompositeAlgorithmSignatures2025".as_slice(),
        domain,
        &[len],
        ctx,
        &digest,
    ]
    .concat())
}

/// A public key bound to a specific signature profile.
#[derive(Clone, Debug)]
pub struct VerificationKey {
    algorithm: Algorithm,
    raw: Vec<u8>,
    der: Vec<u8>,
}
impl VerificationKey {
    fn new(algorithm: Algorithm, raw: Vec<u8>) -> Result<Self> {
        let der = spki(algorithm, &raw).map_err(|_| BAD)?;
        Ok(Self {
            algorithm,
            raw,
            der,
        })
    }
    /// Import one DER SubjectPublicKeyInfo and check its OID, parameters and key shape.
    pub fn from_spki(algorithm: Algorithm, bytes: &[u8]) -> Result<Self> {
        if bytes.len() > 8192 {
            return Err(Error::Limit("public key"));
        }
        let parsed = SubjectPublicKeyInfoRef::from_der(bytes).map_err(|_| BAD)?;
        let raw = parsed.subject_public_key.as_bytes().ok_or(BAD)?;
        let valid = match algorithm.kind {
            Classic(t) => t.validate(raw, false),
            Ml(p, _) => raw.len() == p.public_key_size(),
            Slh(i, _) => raw.len() == [32, 48, 64][usize::from(i % 6 / 2)],
            Composite(p, t, _) => raw
                .get(p.public_key_size()..)
                .is_some_and(|tail| t.validate(tail, true)),
        };
        if !valid {
            return Err(BAD);
        }
        let key = Self::new(algorithm, raw.to_vec())?;
        if key.der != bytes {
            return Err(BAD);
        }
        Ok(key)
    }
    /// DER SubjectPublicKeyInfo.
    pub fn spki(&self) -> &[u8] {
        &self.der
    }
    /// Signature profile.
    pub fn algorithm(&self) -> Algorithm {
        self.algorithm
    }
    /// Verify original message bytes. Traditional signatures require an empty context.
    pub fn verify(&self, msg: &[u8], sig: &[u8], ctx: &[u8]) -> bool {
        self.check(msg, sig, ctx).unwrap_or(false)
    }
    fn check(&self, msg: &[u8], sig: &[u8], ctx: &[u8]) -> Result<bool> {
        let pk = &self.raw;
        match self.algorithm.kind {
            Composite(p, t, domain) => {
                let input = representative(domain, msg, ctx)?;
                let (left, right) = pk.split_at(p.public_key_size());
                let (first, last) = sig.split_at_checked(p.signature_size()).ok_or(BAD)?;
                Ok(mldsa_verify(p, first, &input, left, domain)?
                    && t.verify(right, &input, last, true)?)
            }
            Classic(_) if !ctx.is_empty() => Err(BAD),
            Classic(t) => t.verify(pk, msg, sig, false),
            Ml(p, false) => Ok(mldsa_verify(p, sig, msg, pk, ctx)?),
            Ml(p, true) => pq::hash_ml_verify(p, pk, msg, sig, ctx),
            Slh(i, pre) => pq::slh_verify(i, pre, pk, msg, sig, ctx),
        }
    }
}

/// In-memory signing key. Secret material is never serialized by the document APIs.
pub struct SigningKey {
    key: VerificationKey,
    seed: Zeroizing<Vec<u8>>,
    traditional: Option<Secret>,
}
impl SigningKey {
    /// Generate fresh keys for one profile, including both halves of a composite.
    pub fn generate(algorithm: Algorithm) -> Result<Self> {
        let mut seed = Zeroizing::new(Vec::new());
        let mut traditional = None;
        let mut raw = Vec::new();
        if let Ml(p, _) | Composite(p, ..) = algorithm.kind {
            seed = random(32);
            raw = mldsa_public_key_for(p, &seed)?;
        }
        if let Classic(t) | Composite(_, t, _) = algorithm.kind {
            let (pk, sk) = t.generate()?;
            traditional = Some(sk);
            raw.extend(pk);
        }
        if let Slh(i, _) = algorithm.kind {
            let (pk, sk) = pq::slh_generate(i)?;
            seed = Zeroizing::new(sk);
            raw = pk;
        }
        Ok(Self {
            key: VerificationKey::new(algorithm, raw)?,
            seed,
            traditional,
        })
    }
    /// Import a raw EdDSA or ML-DSA seed. The caller owns and must protect the input.
    pub fn from_seed(algorithm: Algorithm, seed: &[u8]) -> Result<Self> {
        match algorithm.kind {
            Classic(Traditional::Ed(c)) if seed.len() == c.field_size() => Ok(Self {
                key: VerificationKey::new(algorithm, eddsa_public_key_for(c, seed)?)?,
                seed: Zeroizing::default(),
                traditional: Some(Secret::Seed(Zeroizing::new(seed.to_vec()))),
            }),
            Ml(p, _) if seed.len() == 32 => Ok(Self {
                key: VerificationKey::new(algorithm, mldsa_public_key_for(p, seed)?)?,
                seed: Zeroizing::new(seed.to_vec()),
                traditional: None,
            }),
            _ => Err(BAD),
        }
    }
    /// Public part of this key.
    pub fn verification_key(&self) -> &VerificationKey {
        &self.key
    }
    /// Sign original message bytes with an optional post-quantum or composite context.
    pub fn sign(&self, msg: &[u8], ctx: &[u8]) -> Result<Vec<u8>> {
        match self.key.algorithm.kind {
            Composite(p, t, domain) => {
                let input = representative(domain, msg, ctx)?;
                let mut sig = mldsa_sign(p, &input, &self.seed, domain)?;
                sig.extend(t.sign(self.traditional.as_ref().ok_or(BAD)?, &input, true)?);
                Ok(sig)
            }
            Classic(_) if !ctx.is_empty() => Err(BAD),
            Classic(t) => t.sign(self.traditional.as_ref().ok_or(BAD)?, msg, false),
            Ml(p, false) => Ok(mldsa_sign(p, msg, &self.seed, ctx)?),
            Ml(p, true) => pq::hash_ml_sign(p, &self.seed, msg, ctx),
            Slh(i, pre) => pq::slh_sign(i, pre, &self.seed, msg, ctx),
        }
    }
}
