//! DCC whole-document XMLDSig and attached COSE_Sign profiles.
//! Supply public keys independently to authenticate the signer.
use crate::{mcbor, Error, Result};
mod algorithm;
pub mod assessment;
mod canonical;
pub mod cose;
mod keys;
mod pq;
mod traditional;
pub mod xml;
pub use algorithm::Algorithm;
pub use keys::{SigningKey, VerificationKey};

impl From<vanaheimr_cose::CoseError> for Error {
    fn from(_: vanaheimr_cose::CoseError) -> Self {
        Self::Invalid("COSE or signature material")
    }
}

/// Every present signature must verify, even when a family requirement is met.
#[derive(Clone, Copy, Debug, Default)]
pub enum Policy {
    /// At least one signature.
    #[default]
    All,
    /// Require a post-quantum component.
    PostQuantum,
    /// Require both families, separately or in one atomic signature.
    Hybrid,
}

/// Public keys used for verification.
#[derive(Clone, Copy, Debug)]
pub enum Trust<'a> {
    /// Only these independently authenticated keys may verify a signature.
    Pinned(&'a [VerificationKey]),
    /// Require an exact, independently trusted DER leaf certificate in COSE.
    /// Callers are responsible for path, time, usage and revocation checks.
    Certificates(&'a [&'a [u8]]),
    /// Check integrity using embedded SPKI. Never authenticates a sender.
    Embedded,
}
/// Limits, trust source and family policy for document verification.
#[derive(Clone, Copy, Debug)]
pub struct Options<'a> {
    /// Key source. The default empty pin set trusts nobody.
    pub trust: Trust<'a>,
    /// Required algorithm families.
    pub policy: Policy,
    /// Input limits, including signature count.
    pub limits: mcbor::Options,
    /// Maximum number of cryptographic verification attempts across the document.
    pub max_attempts: usize,
}
impl Default for Options<'_> {
    fn default() -> Self {
        Self {
            trust: Trust::Pinned(&[]),
            policy: Policy::All,
            limits: mcbor::Options::default(),
            max_attempts: 256,
        }
    }
}
/// One signature in document order.
#[derive(Debug)]
pub struct SignatureResult {
    /// Identified signature method.
    pub algorithm: Algorithm,
    /// Signature and reference checked successfully.
    pub valid: bool,
    /// Index in the caller's pin list, never an embedded key index.
    pub key_index: Option<usize>,
    /// False when no key material was available.
    pub checked: bool,
    /// Signature verified with an external trusted key.
    pub trusted: bool,
}
/// Integrity and trust are independent of policy and schema status.
/// Structural or unsupported envelopes return an error before a report is issued.
#[derive(Debug)]
pub struct Report {
    /// Per-signature checks.
    pub signatures: Vec<SignatureResult>,
    /// Nonempty set of signatures, all correct.
    pub integrity: bool,
    /// Every signer authenticated against pinned keys.
    pub authenticated: bool,
    /// Verified signatures meet the requested family requirement.
    pub policy_satisfied: bool,
    /// Embedded PTB XSD validation. This does not evaluate metrological rules.
    pub schema_valid: bool,
}
impl Report {
    /// Integrity, signature policy and schema validity. Check authenticated separately.
    pub fn valid(&self) -> bool {
        self.integrity && self.policy_satisfied && self.schema_valid
    }
}

struct Checks<'a> {
    options: Options<'a>,
    attempts: usize,
    results: Vec<SignatureResult>,
}
impl<'a> Checks<'a> {
    fn new(options: Options<'a>) -> Self {
        Self {
            options,
            attempts: 0,
            results: Vec::new(),
        }
    }
    fn check(
        &mut self,
        algorithm: Algorithm,
        data: &[u8],
        sig: &[u8],
        embedded: Option<&[u8]>,
        leaf: Option<&[u8]>,
        matches: bool,
    ) -> Result<()> {
        let imported;
        let keys = match self.options.trust {
            Trust::Pinned(keys) => keys,
            Trust::Embedded | Trust::Certificates(_) => {
                if let Trust::Certificates(pins) = self.options.trust {
                    if !leaf.is_some_and(|cert| pins.contains(&cert)) {
                        return Err(Error::Invalid("untrusted leaf certificate"));
                    }
                }
                imported = VerificationKey::from_spki(
                    algorithm,
                    embedded.ok_or(Error::Invalid("missing embedded SPKI"))?,
                )?;
                std::slice::from_ref(&imported)
            }
        };
        let mut valid = false;
        let mut key_index = None;
        if matches {
            for (index, key) in keys
                .iter()
                .enumerate()
                .filter(|(_, k)| k.algorithm() == algorithm)
            {
                if leaf.is_some() && embedded != Some(key.spki()) {
                    continue;
                }
                if self.attempts >= self.options.max_attempts {
                    return Err(Error::Limit("key attempts"));
                }
                self.attempts += 1;
                if key.verify(data, sig, &[]) {
                    if matches!(self.options.trust, Trust::Pinned(_)) {
                        key_index = Some(index);
                    }
                    valid = true;
                    break;
                }
            }
        }
        self.results.push(SignatureResult {
            algorithm,
            valid,
            checked: !keys.is_empty(),
            key_index,
            trusted: valid && !matches!(self.options.trust, Trust::Embedded),
        });
        Ok(())
    }
    fn unavailable(&mut self, algorithm: Algorithm) {
        self.results.push(SignatureResult {
            algorithm,
            valid: false,
            trusted: false,
            checked: false,
            key_index: None,
        });
    }
    fn finish(self, schema_valid: bool) -> Report {
        let signatures = self.results;
        let integrity = !signatures.is_empty() && signatures.iter().all(|s| s.valid);
        let authenticated = integrity && signatures.iter().all(|s| s.trusted);
        let pq = signatures
            .iter()
            .any(|s| s.valid && s.algorithm.post_quantum());
        let classical = signatures
            .iter()
            .any(|s| s.valid && s.algorithm.classical());
        let policy_satisfied = match self.options.policy {
            Policy::All => integrity,
            Policy::PostQuantum => pq,
            Policy::Hybrid => pq && classical,
        };
        Report {
            integrity,
            authenticated,
            policy_satisfied,
            schema_valid,
            signatures,
        }
    }
}
