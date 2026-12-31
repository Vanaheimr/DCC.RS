//! Native PKCS#8 exchange for the DCC signing profiles.
use super::{
    pq, spki, Algorithm, Classic, Composite, Ml, Secret, SigningKey, Slh, Traditional,
    VerificationKey,
};
use crate::{Error, Result};
use der::{
    asn1::{ObjectIdentifier, OctetStringRef},
    Decode, Encode,
};
use pkcs8::{
    pkcs5::pbes2, EncryptedPrivateKeyInfoRef, LineEnding, PrivateKeyInfoRef, SecretDocument,
};
use rsa::{
    pkcs1::{EncodeRsaPrivateKey, EncodeRsaPublicKey, RsaPrivateKeyRef},
    traits::PublicKeyParts,
    PrivateKey,
};
use sec1::{EcParameters, EcPrivateKey};
use spki::SubjectPublicKeyInfoRef;
use subtle::ConstantTimeEq;
use vanaheimr_cose::{
    ecdsa::ec2_public_key_for, eddsa::eddsa_public_key_for, mldsa::mldsa_public_key_for,
};
use zeroize::Zeroizing;

const BAD: Error = Error::Invalid("PKCS#8 signing key");
const LABEL: &str = "ENCRYPTED PRIVATE KEY";
const MAX_DER: usize = 4096;
const MAX_ITERATIONS: u32 = 10_000_000;

impl Traditional {
    fn append_secret(
        self,
        secret: &Secret,
        public: &[u8],
        composite: bool,
        out: &mut Vec<u8>,
    ) -> Result<()> {
        match (self, secret) {
            (Self::Ec(c), Secret::Seed(scalar)) => {
                let key = EcPrivateKey {
                    private_key: scalar,
                    parameters: if composite {
                        Some(EcParameters::NamedCurve(ObjectIdentifier::new_unwrap(
                            c.oid().ok_or(BAD)?,
                        )))
                    } else {
                        None
                    },
                    public_key: (!composite).then_some(public),
                };
                key.encode_to_vec(out).map_err(|_| BAD)?;
            }
            (Self::Ed(_), Secret::Seed(seed)) => {
                if !composite {
                    out.extend([4, seed.len() as u8]);
                }
                out.extend_from_slice(seed);
            }
            (Self::Rsa(..), Secret::Rsa(key)) => {
                out.extend_from_slice(key.to_pkcs1_der().map_err(|_| BAD)?.as_bytes());
            }
            _ => return Err(BAD),
        }
        Ok(())
    }

    fn import_secret(self, data: &[u8], composite: bool) -> Result<(Vec<u8>, Secret)> {
        match self {
            Self::Ec(c) => {
                let ec = EcPrivateKey::from_der(data).map_err(|_| BAD)?;
                if ec.private_key.len() != c.order_size() {
                    return Err(BAD);
                }
                let public = ec2_public_key_for(c, ec.private_key).map_err(|_| BAD)?;
                // Compare the entire canonical encoding below, including the
                // named curve for composites or the public point for standalone EC.
                Ok((
                    public,
                    Secret::Seed(Zeroizing::new(ec.private_key.to_vec())),
                ))
            }
            Self::Ed(c) => {
                let seed = if composite {
                    data
                } else {
                    <&OctetStringRef>::from_der(data)
                        .map_err(|_| BAD)?
                        .as_bytes()
                };
                if seed.len() != c.field_size() {
                    return Err(BAD);
                }
                Ok((
                    eddsa_public_key_for(c, seed).map_err(|_| BAD)?,
                    Secret::Seed(Zeroizing::new(seed.to_vec())),
                ))
            }
            Self::Rsa(bits, ..) => {
                let fields = RsaPrivateKeyRef::from_der(data).map_err(|_| BAD)?;
                if fields.modulus.as_bytes().len() != bits / 8 {
                    return Err(BAD);
                }
                let key = PrivateKey::try_from(fields).map_err(|_| BAD)?;
                if key.n().bit_width() as usize != bits {
                    return Err(BAD);
                }
                key.validate().map_err(|_| BAD)?;
                let public = key.to_public_key().to_pkcs1_der().map_err(|_| BAD)?;
                Ok((public.as_bytes().to_vec(), Secret::Rsa(Box::new(key))))
            }
        }
    }
}

impl SigningKey {
    fn payload(&self) -> Result<Zeroizing<Vec<u8>>> {
        let mut bytes = Zeroizing::new(Vec::with_capacity(MAX_DER));
        let secret = || self.traditional.as_ref().ok_or(BAD);
        match self.key.algorithm.kind {
            Classic(t) => t.append_secret(secret()?, &self.key.raw, false, &mut bytes)?,
            Ml(..) => {
                // Seed-only ML-DSA-PrivateKey, [0] IMPLICIT OCTET STRING.
                bytes.extend([0x80, 32]);
                bytes.extend_from_slice(&self.seed);
            }
            Slh(..) => bytes.extend_from_slice(&self.seed),
            Composite(p, t, _) => {
                bytes.extend_from_slice(&self.seed);
                t.append_secret(
                    secret()?,
                    &self.key.raw[p.public_key_size()..],
                    true,
                    &mut bytes,
                )?;
            }
        }
        Ok(bytes)
    }

    /// Export canonical unencrypted PKCS#8 DER in a zeroizing document.
    /// Keep this value private. Use encrypted PEM for transport.
    pub fn to_pkcs8_der(&self) -> Result<SecretDocument> {
        let public = SubjectPublicKeyInfoRef::from_der(self.key.spki()).map_err(|_| BAD)?;
        let payload = self.payload()?;
        let info = PrivateKeyInfoRef::new(
            public.algorithm,
            OctetStringRef::new(&payload).map_err(|_| BAD)?,
        );
        SecretDocument::encode_msg(&info).map_err(|_| BAD)
    }

    /// Import strict PKCS#8 DER for a specified DCC profile and derive the public key.
    /// The caller is responsible for clearing the input.
    pub fn from_pkcs8_der(algorithm: Algorithm, bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_DER {
            return Err(BAD);
        }
        let info = PrivateKeyInfoRef::from_der(bytes).map_err(|_| BAD)?;
        // SPKI and PrivateKeyInfo use the same profile-specific identifier.
        let expected = spki(algorithm, &[]).map_err(|_| BAD)?;
        if info.algorithm
            != SubjectPublicKeyInfoRef::from_der(&expected)
                .map_err(|_| BAD)?
                .algorithm
            || info.public_key.is_some()
        {
            return Err(BAD);
        }
        let data = info.private_key.as_bytes();
        let mut seed = Zeroizing::default();
        let mut traditional = None;
        let raw = match algorithm.kind {
            Classic(t) => {
                let (pk, sk) = t.import_secret(data, false)?;
                traditional = Some(sk);
                pk
            }
            Ml(p, _) => {
                let [0x80, 32, material @ ..] = data else {
                    return Err(BAD);
                };
                if material.len() != 32 {
                    return Err(BAD);
                }
                seed = Zeroizing::new(material.to_vec());
                mldsa_public_key_for(p, &seed).map_err(|_| BAD)?
            }
            Slh(index, _) => {
                let pk = pq::slh_public(index, data)?;
                seed = Zeroizing::new(data.to_vec());
                pk
            }
            Composite(p, t, _) => {
                let (left, right) = data.split_at_checked(32).ok_or(BAD)?;
                let (pk, sk) = t.import_secret(right, true)?;
                traditional = Some(sk);
                seed = Zeroizing::new(left.to_vec());
                let mut public = mldsa_public_key_for(p, left).map_err(|_| BAD)?;
                public.extend(pk);
                public
            }
        };
        let key = Self {
            key: VerificationKey::new(algorithm, raw)?,
            seed,
            traditional,
        };
        // Reject ignored attributes, noncanonical EC components and changes
        // to PKCS#1 fields on re-encoding.
        if !bool::from(key.to_pkcs8_der()?.as_bytes().ct_eq(bytes)) {
            return Err(BAD);
        }
        Ok(key)
    }

    /// Encrypt with PBES2, PBKDF2-HMAC-SHA256 (600,000 iterations) and AES-256-CBC.
    pub fn to_encrypted_pkcs8_pem(&self, password: &str) -> Result<Zeroizing<String>> {
        self.to_encrypted_pkcs8_pem_with_iterations(password, 600_000)
    }

    /// As above, with an explicit work factor for interoperability testing.
    /// Low iteration counts are suitable only for disposable test keys.
    pub fn to_encrypted_pkcs8_pem_with_iterations(
        &self,
        password: &str,
        iterations: u32,
    ) -> Result<Zeroizing<String>> {
        if password.is_empty() || !(1..=MAX_ITERATIONS).contains(&iterations) {
            return Err(BAD);
        }
        let params = pbes2::Parameters::generate_pbkdf2_sha256_aes256cbc(
            iterations,
            &rand::random::<[u8; 16]>(),
            rand::random(),
        )
        .map_err(|_| BAD)?;
        let der = self.to_pkcs8_der()?;
        let info = PrivateKeyInfoRef::from_der(der.as_bytes()).map_err(|_| BAD)?;
        info.encrypt_with_params(params, password.as_bytes())
            .map_err(|_| BAD)?
            .to_pem(LABEL, LineEnding::LF)
            .map_err(|_| BAD)
    }

    /// Import one encrypted PEM document with bounded PBKDF2 work.
    /// Authenticate the source separately. PBES2-CBC does not establish trust.
    pub fn from_encrypted_pkcs8_pem(
        algorithm: Algorithm,
        pem: &str,
        password: &str,
    ) -> Result<Self> {
        if pem.len() > 8192
            || password.is_empty()
            || !pem.starts_with("-----BEGIN ENCRYPTED PRIVATE KEY-----")
        {
            return Err(BAD);
        }
        let (label, der) = SecretDocument::from_pem(pem).map_err(|_| BAD)?;
        if label != LABEL {
            return Err(BAD);
        }
        let info = EncryptedPrivateKeyInfoRef::from_der(der.as_bytes()).map_err(|_| BAD)?;
        let params = info.encryption_algorithm.pbes2().ok_or(BAD)?;
        let kdf = params.kdf.pbkdf2().ok_or(BAD)?;
        if !matches!(params.encryption, pbes2::EncryptionScheme::Aes256Cbc { .. })
            || kdf.prf != pbes2::Pbkdf2Prf::HmacWithSha256
            || !matches!(kdf.key_length, None | Some(32))
            || kdf.salt.as_bytes().len() < 8
            || !(1..=MAX_ITERATIONS).contains(&kdf.iteration_count)
        {
            return Err(BAD);
        }
        let plain = info.decrypt(password.as_bytes()).map_err(|_| BAD)?;
        Self::from_pkcs8_der(algorithm, plain.as_bytes())
    }
}
