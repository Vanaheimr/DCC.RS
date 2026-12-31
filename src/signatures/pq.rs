//! FIPS 204 and 205 prehash profiles. Digest OIDs include the DER tag and length.
use super::algorithm::Hash;
use crate::{Error, Result};
use fips205::pre_hash::*;
use sha3::{
    digest::{ExtendableOutput, Update},
    Shake128, Shake256,
};
use vanaheimr_cose::MldsaParam;

pub(super) fn shake256(msg: &[u8]) -> Vec<u8> {
    let mut out = vec![0; 64];
    Shake256::default().chain(msg).finalize_xof_into(&mut out);
    out
}
fn prehash(index: u8, msg: &[u8]) -> (Vec<u8>, [u8; 11]) {
    match index {
        0 | 1 => (Hash::H256.digest(msg), SHA2_256),
        2..=5 => (Hash::H512.digest(msg), SHA2_512),
        6 | 7 => {
            let mut out = vec![0; 32];
            Shake128::default().chain(msg).finalize_xof_into(&mut out);
            (out, SHAKE_128)
        }
        _ => (shake256(msg), SHAKE_256),
    }
}
const BAD: Error = Error::Invalid("post-quantum material");

macro_rules! ml {
    ($p:expr,$body:block) => {
        match $p {
            MldsaParam::MlDsa44 => {
                use fips204::ml_dsa_44 as alg;
                $body
            }
            MldsaParam::MlDsa65 => {
                use fips204::ml_dsa_65 as alg;
                $body
            }
            MldsaParam::MlDsa87 => {
                use fips204::ml_dsa_87 as alg;
                $body
            }
        }
    };
}
pub(super) fn hash_ml_sign(p: MldsaParam, seed: &[u8], msg: &[u8], ctx: &[u8]) -> Result<Vec<u8>> {
    use fips204::traits::{KeyGen, Signer};
    let digest = Hash::H512.digest(msg);
    ml!(p, {
        let (_, key) = alg::KG::keygen_from_seed(seed.try_into().map_err(|_| BAD)?);
        Ok(key
            .try_hash_sign(&digest, ctx, &SHA2_512)
            .map_err(|_| BAD)?
            .to_vec())
    })
}
pub(super) fn hash_ml_verify(
    p: MldsaParam,
    pk: &[u8],
    msg: &[u8],
    sig: &[u8],
    ctx: &[u8],
) -> Result<bool> {
    use fips204::traits::{SerDes, Verifier};
    let digest = Hash::H512.digest(msg);
    ml!(p, {
        let key =
            alg::PublicKey::try_from_bytes(pk.try_into().map_err(|_| BAD)?).map_err(|_| BAD)?;
        Ok(key.hash_verify(&digest, sig.try_into().map_err(|_| BAD)?, ctx, &SHA2_512))
    })
}
macro_rules! slh {
    ($index:expr,$body:block) => {
        match $index {
            0 => {
                use fips205::slh_dsa_sha2_128s as alg;
                $body
            }
            1 => {
                use fips205::slh_dsa_sha2_128f as alg;
                $body
            }
            2 => {
                use fips205::slh_dsa_sha2_192s as alg;
                $body
            }
            3 => {
                use fips205::slh_dsa_sha2_192f as alg;
                $body
            }
            4 => {
                use fips205::slh_dsa_sha2_256s as alg;
                $body
            }
            5 => {
                use fips205::slh_dsa_sha2_256f as alg;
                $body
            }
            6 => {
                use fips205::slh_dsa_shake_128s as alg;
                $body
            }
            7 => {
                use fips205::slh_dsa_shake_128f as alg;
                $body
            }
            8 => {
                use fips205::slh_dsa_shake_192s as alg;
                $body
            }
            9 => {
                use fips205::slh_dsa_shake_192f as alg;
                $body
            }
            10 => {
                use fips205::slh_dsa_shake_256s as alg;
                $body
            }
            11 => {
                use fips205::slh_dsa_shake_256f as alg;
                $body
            }
            _ => Err(BAD),
        }
    };
}
pub(super) fn slh_generate(index: u8) -> Result<(Vec<u8>, Vec<u8>)> {
    use fips205::traits::SerDes;
    slh!(index, {
        let (pk, sk) = alg::try_keygen().map_err(|_| BAD)?;
        Ok((pk.into_bytes().to_vec(), sk.into_bytes().to_vec()))
    })
}
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn slh_public(index: u8, sk: &[u8]) -> Result<Vec<u8>> {
    use fips205::traits::{SerDes, Signer};
    slh!(index, {
        // The FIPS 205 importer also recomputes and checks the public root.
        let key =
            alg::PrivateKey::try_from_bytes(sk.try_into().map_err(|_| BAD)?).map_err(|_| BAD)?;
        Ok(key.get_public_key().into_bytes().to_vec())
    })
}

pub(super) fn slh_sign(
    index: u8,
    hashed: bool,
    sk: &[u8],
    msg: &[u8],
    ctx: &[u8],
) -> Result<Vec<u8>> {
    use fips205::traits::{SerDes, Signer};
    slh!(index, {
        let key =
            alg::PrivateKey::try_from_bytes(sk.try_into().map_err(|_| BAD)?).map_err(|_| BAD)?;
        let sig = if hashed {
            let (hash, oid) = prehash(index, msg);
            key.try_hash_sign(&hash, ctx, &oid, true)
        } else {
            key.try_sign(msg, ctx, true)
        };
        Ok(sig.map_err(|_| BAD)?.to_vec())
    })
}
pub(super) fn slh_verify(
    index: u8,
    hashed: bool,
    pk: &[u8],
    msg: &[u8],
    sig: &[u8],
    ctx: &[u8],
) -> Result<bool> {
    use fips205::traits::{SerDes, Verifier};
    slh!(index, {
        let key =
            alg::PublicKey::try_from_bytes(pk.try_into().map_err(|_| BAD)?).map_err(|_| BAD)?;
        let sig = sig.try_into().map_err(|_| BAD)?;
        Ok(if hashed {
            let (hash, oid) = prehash(index, msg);
            key.hash_verify(&hash, sig, ctx, &oid)
        } else {
            key.verify(msg, sig, ctx)
        })
    })
}
