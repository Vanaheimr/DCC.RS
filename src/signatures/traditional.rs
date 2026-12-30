use super::algorithm::{
    Hash::{self, *},
    Traditional::{self, *},
};
use crate::{Error, Result};
use der::{asn1::UintRef, Decode, Encode, Sequence};
use rsa::{
    pkcs1::{DecodeRsaPublicKey, EncodeRsaPublicKey},
    traits::PublicKeyParts,
    Pkcs1v15Sign, PrivateKey, Pss, PublicKey,
};
use sha2::{Sha256, Sha384, Sha512};
use vanaheimr_cose::{
    ecdsa::*,
    eddsa::*,
    CoseCurve::{self, *},
};
use zeroize::Zeroizing;

const BAD: Error = Error::Invalid("traditional signature material");
pub(super) enum Secret {
    Seed(Zeroizing<Vec<u8>>),
    Rsa(Box<PrivateKey>),
}

pub(super) fn random(len: usize) -> Zeroizing<Vec<u8>> {
    let mut seed = Zeroizing::new(vec![0u8; len]);
    rand::fill(seed.as_mut_slice());
    seed
}

fn hash(curve: CoseCurve) -> Hash {
    match curve {
        P384 | BrainpoolP384r1 => H384,
        P521 => H512,
        _ => H256,
    }
}

// RFC 10073 uses DER ECDSA inside composites. XMLDSig and COSE use fixed-width r || s.
#[derive(Sequence)]
struct Pair<'a> {
    r: UintRef<'a>,
    s: UintRef<'a>,
}
fn encode_der(sig: &[u8]) -> der::Result<Vec<u8>> {
    let (r, s) = sig.split_at(sig.len() / 2);
    Pair {
        r: UintRef::new(r)?,
        s: UintRef::new(s)?,
    }
    .to_der()
}
fn compact(sig: &[u8], width: usize) -> Result<Vec<u8>> {
    let pair = Pair::from_der(sig).map_err(|_| BAD)?;
    let mut out = vec![0; 2 * width];
    for (slot, n) in out.chunks_exact_mut(width).zip([pair.r, pair.s]) {
        let start = width.checked_sub(n.as_bytes().len()).ok_or(BAD)?;
        slot[start..].copy_from_slice(n.as_bytes());
    }
    Ok(out)
}

macro_rules! padding {
    ($hash:expr,$pss:expr,|$pad:ident|$call:expr) => {{
        macro_rules! apply {
            ($d:ty) => {
                if $pss {
                    let $pad = Pss::<$d>::new_blinded();
                    $call
                } else {
                    let $pad = Pkcs1v15Sign::new::<$d>();
                    $call
                }
            };
        }
        match $hash {
            H256 => apply!(Sha256),
            H384 => apply!(Sha384),
            H512 => apply!(Sha512),
        }
    }};
}

impl Traditional {
    pub(super) fn generate(self) -> Result<(Vec<u8>, Secret)> {
        match self {
            Ec(c) => {
                for _ in 0..128 {
                    let mut seed = random(c.order_size());
                    if c == P521 {
                        seed[0] &= 1;
                    }
                    if let Ok(pk) = ec2_public_key_for(c, &seed) {
                        return Ok((pk, Secret::Seed(seed)));
                    }
                }
                Err(BAD)
            }
            Ed(c) => {
                let seed = random(c.field_size());
                Ok((eddsa_public_key_for(c, &seed)?, Secret::Seed(seed)))
            }
            Rsa(bits, ..) => {
                let key = PrivateKey::new(&mut rand::rng(), bits).map_err(|_| BAD)?;
                let pk = key.to_public_key().to_pkcs1_der().map_err(|_| BAD)?;
                Ok((pk.as_bytes().to_vec(), Secret::Rsa(Box::new(key))))
            }
        }
    }
    pub(super) fn validate(self, pk: &[u8], composite: bool) -> bool {
        match self {
            Ec(c) => {
                pk.first() == Some(&4)
                    && pk.len() == 1 + 2 * c.field_size()
                    && ec2_is_on_curve(c, pk)
            }
            Ed(c) => pk.len() == c.field_size() && pk.iter().any(|b| *b != 0),
            Rsa(bits, ..) => {
                pk.len() <= 1100
                    && PublicKey::from_pkcs1_der(pk).is_ok_and(|key| {
                        let n = key.n().bit_width() as usize;
                        if composite {
                            n == bits
                        } else {
                            (2048..=8192).contains(&n)
                        }
                    })
            }
        }
    }
    pub(super) fn sign(self, secret: &Secret, msg: &[u8], composite: bool) -> Result<Vec<u8>> {
        match (self, secret) {
            (Ec(c), Secret::Seed(sk)) => {
                let sig = ecdsa_sign(c, &hash(c).digest(msg), sk)?;
                if composite {
                    encode_der(&sig).map_err(|_| BAD)
                } else {
                    Ok(sig)
                }
            }
            (Ed(c), Secret::Seed(sk)) => Ok(eddsa_sign(c, msg, sk)?),
            (Rsa(_, pss, h), Secret::Rsa(key)) => {
                let d = h.digest(msg);
                padding!(h, pss, |pad| key.sign_with_rng(&mut rand::rng(), pad, &d))
                    .map_err(|_| BAD)
            }
            _ => Err(BAD),
        }
    }
    pub(super) fn verify(self, pk: &[u8], msg: &[u8], sig: &[u8], composite: bool) -> Result<bool> {
        match self {
            Ec(c) => {
                let raw;
                let sig = if composite {
                    raw = compact(sig, c.order_size())?;
                    raw.as_slice()
                } else {
                    sig
                };
                Ok(ecdsa_verify(c, sig, &hash(c).digest(msg), pk)?)
            }
            Ed(c) => Ok(eddsa_verify(c, sig, msg, pk)?),
            Rsa(_, pss, h) => {
                let key = PublicKey::from_pkcs1_der(pk).map_err(|_| BAD)?;
                let d = h.digest(msg);
                Ok(sig.len() == key.size()
                    && padding!(h, pss, |pad| key.verify(pad, &d, sig)).is_ok())
            }
        }
    }
}
