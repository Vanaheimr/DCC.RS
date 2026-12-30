use crate::{Error, Result};
use sha2::{Digest, Sha256, Sha384, Sha512};
use vanaheimr_cose::{
    CoseCurve::{self, *},
    MldsaParam::{self, *},
};
use Hash::*;
use Kind::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Hash {
    H256,
    H384,
    H512,
}
impl Hash {
    pub(super) fn digest(self, data: &[u8]) -> Vec<u8> {
        match self {
            H256 => Sha256::digest(data).to_vec(),
            H384 => Sha384::digest(data).to_vec(),
            H512 => Sha512::digest(data).to_vec(),
        }
    }
    pub(super) fn uri(self) -> &'static str {
        match self {
            H256 => "http://www.w3.org/2001/04/xmlenc#sha256",
            H384 => "http://www.w3.org/2001/04/xmldsig-more#sha384",
            H512 => "http://www.w3.org/2001/04/xmlenc#sha512",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Traditional {
    Ec(CoseCurve),
    Ed(CoseCurve),
    Rsa(usize, bool, Hash),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Kind {
    Classic(Traditional),
    Ml(MldsaParam, bool),
    Slh(u8, bool),
    Composite(MldsaParam, Traditional, &'static [u8]),
}

/// Closed registry of DCC signature profiles shared by XMLDSig and COSE.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Algorithm {
    name: &'static str,
    pub(super) kind: Kind,
    pub(super) oid: &'static str,
    pub(super) cose: Option<i64>,
}
macro_rules! spec {
    ($name:literal,$kind:expr,$oid:literal,$cose:expr) => {
        Algorithm {
            name: $name,
            kind: $kind,
            oid: $oid,
            cose: $cose,
        }
    };
}
impl Algorithm {
    /// Supported profiles, including the 18 atomic RFC 10073 combinations.
    pub const ALL: &'static [Self] = &[
        spec!(
            "p256",
            Classic(Traditional::Ec(P256)),
            "1.2.840.10045.2.1",
            Some(-7)
        ),
        spec!(
            "p384",
            Classic(Traditional::Ec(P384)),
            "1.2.840.10045.2.1",
            Some(-35)
        ),
        spec!(
            "p521",
            Classic(Traditional::Ec(P521)),
            "1.2.840.10045.2.1",
            Some(-36)
        ),
        spec!(
            "ed25519",
            Classic(Traditional::Ed(Ed25519)),
            "1.3.101.112",
            Some(-8)
        ),
        spec!(
            "ed448",
            Classic(Traditional::Ed(Ed448)),
            "1.3.101.113",
            Some(-8)
        ),
        spec!(
            "rsa-sha256",
            Classic(Traditional::Rsa(3072, false, H256)),
            "1.2.840.113549.1.1.1",
            Some(-257)
        ),
        spec!(
            "rsa-sha384",
            Classic(Traditional::Rsa(3072, false, H384)),
            "1.2.840.113549.1.1.1",
            Some(-258)
        ),
        spec!(
            "rsa-sha512",
            Classic(Traditional::Rsa(3072, false, H512)),
            "1.2.840.113549.1.1.1",
            Some(-259)
        ),
        spec!(
            "sha256-rsa-MGF1",
            Classic(Traditional::Rsa(3072, true, H256)),
            "1.2.840.113549.1.1.1",
            Some(-37)
        ),
        spec!(
            "sha384-rsa-MGF1",
            Classic(Traditional::Rsa(3072, true, H384)),
            "1.2.840.113549.1.1.1",
            Some(-38)
        ),
        spec!(
            "sha512-rsa-MGF1",
            Classic(Traditional::Rsa(3072, true, H512)),
            "1.2.840.113549.1.1.1",
            Some(-39)
        ),
        spec!(
            "ml-dsa-44",
            Ml(MlDsa44, false),
            "2.16.840.1.101.3.4.3.17",
            Some(-48)
        ),
        spec!(
            "ml-dsa-65",
            Ml(MlDsa65, false),
            "2.16.840.1.101.3.4.3.18",
            Some(-49)
        ),
        spec!(
            "ml-dsa-87",
            Ml(MlDsa87, false),
            "2.16.840.1.101.3.4.3.19",
            Some(-50)
        ),
        spec!(
            "slh-dsa-sha2-128s",
            Slh(0, false),
            "2.16.840.1.101.3.4.3.20",
            None
        ),
        spec!(
            "slh-dsa-sha2-128f",
            Slh(1, false),
            "2.16.840.1.101.3.4.3.21",
            None
        ),
        spec!(
            "slh-dsa-sha2-192s",
            Slh(2, false),
            "2.16.840.1.101.3.4.3.22",
            None
        ),
        spec!(
            "slh-dsa-sha2-192f",
            Slh(3, false),
            "2.16.840.1.101.3.4.3.23",
            None
        ),
        spec!(
            "slh-dsa-sha2-256s",
            Slh(4, false),
            "2.16.840.1.101.3.4.3.24",
            None
        ),
        spec!(
            "slh-dsa-sha2-256f",
            Slh(5, false),
            "2.16.840.1.101.3.4.3.25",
            None
        ),
        spec!(
            "slh-dsa-shake-128s",
            Slh(6, false),
            "2.16.840.1.101.3.4.3.26",
            None
        ),
        spec!(
            "slh-dsa-shake-128f",
            Slh(7, false),
            "2.16.840.1.101.3.4.3.27",
            None
        ),
        spec!(
            "slh-dsa-shake-192s",
            Slh(8, false),
            "2.16.840.1.101.3.4.3.28",
            None
        ),
        spec!(
            "slh-dsa-shake-192f",
            Slh(9, false),
            "2.16.840.1.101.3.4.3.29",
            None
        ),
        spec!(
            "slh-dsa-shake-256s",
            Slh(10, false),
            "2.16.840.1.101.3.4.3.30",
            None
        ),
        spec!(
            "slh-dsa-shake-256f",
            Slh(11, false),
            "2.16.840.1.101.3.4.3.31",
            None
        ),
        spec!(
            "hash-ml-dsa-44-with-sha512",
            Ml(MlDsa44, true),
            "2.16.840.1.101.3.4.3.32",
            None
        ),
        spec!(
            "hash-ml-dsa-65-with-sha512",
            Ml(MlDsa65, true),
            "2.16.840.1.101.3.4.3.33",
            None
        ),
        spec!(
            "hash-ml-dsa-87-with-sha512",
            Ml(MlDsa87, true),
            "2.16.840.1.101.3.4.3.34",
            None
        ),
        spec!(
            "hash-slh-dsa-sha2-128s-with-sha256",
            Slh(0, true),
            "2.16.840.1.101.3.4.3.35",
            None
        ),
        spec!(
            "hash-slh-dsa-sha2-128f-with-sha256",
            Slh(1, true),
            "2.16.840.1.101.3.4.3.36",
            None
        ),
        spec!(
            "hash-slh-dsa-sha2-192s-with-sha512",
            Slh(2, true),
            "2.16.840.1.101.3.4.3.37",
            None
        ),
        spec!(
            "hash-slh-dsa-sha2-192f-with-sha512",
            Slh(3, true),
            "2.16.840.1.101.3.4.3.38",
            None
        ),
        spec!(
            "hash-slh-dsa-sha2-256s-with-sha512",
            Slh(4, true),
            "2.16.840.1.101.3.4.3.39",
            None
        ),
        spec!(
            "hash-slh-dsa-sha2-256f-with-sha512",
            Slh(5, true),
            "2.16.840.1.101.3.4.3.40",
            None
        ),
        spec!(
            "hash-slh-dsa-shake-128s-with-shake128",
            Slh(6, true),
            "2.16.840.1.101.3.4.3.41",
            None
        ),
        spec!(
            "hash-slh-dsa-shake-128f-with-shake128",
            Slh(7, true),
            "2.16.840.1.101.3.4.3.42",
            None
        ),
        spec!(
            "hash-slh-dsa-shake-192s-with-shake256",
            Slh(8, true),
            "2.16.840.1.101.3.4.3.43",
            None
        ),
        spec!(
            "hash-slh-dsa-shake-192f-with-shake256",
            Slh(9, true),
            "2.16.840.1.101.3.4.3.44",
            None
        ),
        spec!(
            "hash-slh-dsa-shake-256s-with-shake256",
            Slh(10, true),
            "2.16.840.1.101.3.4.3.45",
            None
        ),
        spec!(
            "hash-slh-dsa-shake-256f-with-shake256",
            Slh(11, true),
            "2.16.840.1.101.3.4.3.46",
            None
        ),
        spec!(
            "mldsa44-rsa2048-pss-sha256",
            Composite(
                MlDsa44,
                Traditional::Rsa(2048, true, H256),
                b"COMPSIG-MLDSA44-RSA2048-PSS-SHA256"
            ),
            "1.3.6.1.5.5.7.6.37",
            None
        ),
        spec!(
            "mldsa44-rsa2048-pkcs15-sha256",
            Composite(
                MlDsa44,
                Traditional::Rsa(2048, false, H256),
                b"COMPSIG-MLDSA44-RSA2048-PKCS15-SHA256"
            ),
            "1.3.6.1.5.5.7.6.38",
            None
        ),
        spec!(
            "mldsa44-ed25519-sha512",
            Composite(
                MlDsa44,
                Traditional::Ed(Ed25519),
                b"COMPSIG-MLDSA44-Ed25519-SHA512"
            ),
            "1.3.6.1.5.5.7.6.39",
            None
        ),
        spec!(
            "mldsa44-ecdsa-p256-sha256",
            Composite(
                MlDsa44,
                Traditional::Ec(P256),
                b"COMPSIG-MLDSA44-ECDSA-P256-SHA256"
            ),
            "1.3.6.1.5.5.7.6.40",
            None
        ),
        spec!(
            "mldsa65-rsa3072-pss-sha512",
            Composite(
                MlDsa65,
                Traditional::Rsa(3072, true, H256),
                b"COMPSIG-MLDSA65-RSA3072-PSS-SHA512"
            ),
            "1.3.6.1.5.5.7.6.41",
            None
        ),
        spec!(
            "mldsa65-rsa3072-pkcs15-sha512",
            Composite(
                MlDsa65,
                Traditional::Rsa(3072, false, H256),
                b"COMPSIG-MLDSA65-RSA3072-PKCS15-SHA512"
            ),
            "1.3.6.1.5.5.7.6.42",
            None
        ),
        spec!(
            "mldsa65-rsa4096-pss-sha512",
            Composite(
                MlDsa65,
                Traditional::Rsa(4096, true, H384),
                b"COMPSIG-MLDSA65-RSA4096-PSS-SHA512"
            ),
            "1.3.6.1.5.5.7.6.43",
            None
        ),
        spec!(
            "mldsa65-rsa4096-pkcs15-sha512",
            Composite(
                MlDsa65,
                Traditional::Rsa(4096, false, H384),
                b"COMPSIG-MLDSA65-RSA4096-PKCS15-SHA512"
            ),
            "1.3.6.1.5.5.7.6.44",
            None
        ),
        spec!(
            "mldsa65-ecdsa-p256-sha512",
            Composite(
                MlDsa65,
                Traditional::Ec(P256),
                b"COMPSIG-MLDSA65-ECDSA-P256-SHA512"
            ),
            "1.3.6.1.5.5.7.6.45",
            None
        ),
        spec!(
            "mldsa65-ecdsa-p384-sha512",
            Composite(
                MlDsa65,
                Traditional::Ec(P384),
                b"COMPSIG-MLDSA65-ECDSA-P384-SHA512"
            ),
            "1.3.6.1.5.5.7.6.46",
            None
        ),
        spec!(
            "mldsa65-ecdsa-brainpoolp256r1-sha512",
            Composite(
                MlDsa65,
                Traditional::Ec(BrainpoolP256r1),
                b"COMPSIG-MLDSA65-ECDSA-BP256-SHA512"
            ),
            "1.3.6.1.5.5.7.6.47",
            None
        ),
        spec!(
            "mldsa65-ed25519-sha512",
            Composite(
                MlDsa65,
                Traditional::Ed(Ed25519),
                b"COMPSIG-MLDSA65-Ed25519-SHA512"
            ),
            "1.3.6.1.5.5.7.6.48",
            None
        ),
        spec!(
            "mldsa87-ecdsa-p384-sha512",
            Composite(
                MlDsa87,
                Traditional::Ec(P384),
                b"COMPSIG-MLDSA87-ECDSA-P384-SHA512"
            ),
            "1.3.6.1.5.5.7.6.49",
            None
        ),
        spec!(
            "mldsa87-ecdsa-brainpoolp384r1-sha512",
            Composite(
                MlDsa87,
                Traditional::Ec(BrainpoolP384r1),
                b"COMPSIG-MLDSA87-ECDSA-BP384-SHA512"
            ),
            "1.3.6.1.5.5.7.6.50",
            None
        ),
        spec!(
            "mldsa87-ed448-shake256",
            Composite(
                MlDsa87,
                Traditional::Ed(Ed448),
                b"COMPSIG-MLDSA87-Ed448-SHAKE256"
            ),
            "1.3.6.1.5.5.7.6.51",
            None
        ),
        spec!(
            "mldsa87-rsa3072-pss-sha512",
            Composite(
                MlDsa87,
                Traditional::Rsa(3072, true, H256),
                b"COMPSIG-MLDSA87-RSA3072-PSS-SHA512"
            ),
            "1.3.6.1.5.5.7.6.52",
            None
        ),
        spec!(
            "mldsa87-rsa4096-pss-sha512",
            Composite(
                MlDsa87,
                Traditional::Rsa(4096, true, H384),
                b"COMPSIG-MLDSA87-RSA4096-PSS-SHA512"
            ),
            "1.3.6.1.5.5.7.6.53",
            None
        ),
        spec!(
            "mldsa87-ecdsa-p521-sha512",
            Composite(
                MlDsa87,
                Traditional::Ec(P521),
                b"COMPSIG-MLDSA87-ECDSA-P521-SHA512"
            ),
            "1.3.6.1.5.5.7.6.54",
            None
        ),
    ];
    /// Stable profile identifier.
    pub fn name(self) -> &'static str {
        self.name
    }
    /// Whether this signature includes a post-quantum component.
    pub fn post_quantum(self) -> bool {
        !matches!(self.kind, Classic(_))
    }
    /// Whether this signature includes a traditional component.
    pub fn classical(self) -> bool {
        matches!(self.kind, Classic(_) | Composite(..))
    }
    pub(super) fn digest(self) -> Hash {
        match self.kind {
            Classic(Traditional::Ec(P256) | Traditional::Ed(Ed25519)) | Ml(MlDsa44, false) => H256,
            Classic(Traditional::Ec(P384)) => H384,
            Classic(Traditional::Rsa(_, _, h)) => h,
            _ => H512,
        }
    }
    /// XMLDSig SignatureMethod URI.
    pub fn uri(self) -> String {
        let id = self.name;
        match self.kind {
            Ml(_, true) | Slh(_, true) => format!("urn:oid:{}", self.oid),
            Classic(Traditional::Ed(_)) => {
                format!("http://www.w3.org/2021/04/xmldsig-more#eddsa-{id}")
            }
            Classic(Traditional::Rsa(_, true, _)) => {
                format!("http://www.w3.org/2007/05/xmldsig-more#{id}")
            }
            Classic(_) => format!(
                "http://www.w3.org/2001/04/xmldsig-more#{}",
                match id {
                    "p256" => "ecdsa-sha256",
                    "p384" => "ecdsa-sha384",
                    "p521" => "ecdsa-sha512",
                    _ => id,
                }
            ),
            _ => format!("http://www.w3.org/2026/08/xmldsig-more#{id}"),
        }
    }
}
impl std::str::FromStr for Algorithm {
    type Err = Error;
    fn from_str(id: &str) -> Result<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|a| a.name == id)
            .ok_or(Error::Unsupported("signature profile"))
    }
}
