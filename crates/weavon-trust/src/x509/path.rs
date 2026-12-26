use std::fmt;

use super::Certificate;
use crate::crypto::{SignatureVerifier, VerifyError};

/// The bits of `keyUsage` that let a key sign other data than certificates
/// and revocation lists (RFC 5280, 4.2.1.3).
const DIGITAL_SIGNATURE: u32 = 0;
const CONTENT_COMMITMENT: u32 = 1;
/// The bit of `keyUsage` that lets a key sign certificates.
const SIGNS_CERTIFICATES: u32 = 5;
const MAX_PATH_LEN: usize = 10;
const MAX_SIGNATURE_CHECKS: usize = 100;

/// The certificates that a user trusts.
#[derive(Debug, Clone, Default)]
pub struct TrustAnchors(Vec<Certificate>);

/// What a certificate path is checked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Purpose {
    Document,
    Timestamp,
}

/// Why no path of certificates leads from a signer to a trusted
/// certificate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PathError {
    /// No trusted certificate issued the certificate of the signer, directly
    /// or through the other certificates.
    NoTrustedIssuer,
    /// A certificate is not valid at the asked time.
    NotValidAtTime,
    /// The signature of a certificate did not pass its check.
    Signature(VerifyError),
    /// The `keyUsage` of the signer permits neither `digitalSignature` nor
    /// `contentCommitment`.
    NotASigner,
    /// A certificate of the path cannot issue certificates, or cannot issue
    /// a path of this length.
    NotAnIssuer,
    /// A certificate has a critical extension that this crate does not know.
    UnknownCriticalExtension,
    /// The `extKeyUsage` of a certificate does not permit this use.
    WrongPurpose,
}

impl fmt::Display for PathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            PathError::NoTrustedIssuer => {
                "no trusted certificate issued the certificate of the signer"
            }
            PathError::NotValidAtTime => "a certificate is not valid at the time",
            PathError::Signature(error) => {
                return write!(f, "a certificate did not pass its check ({error})");
            }
            PathError::NotASigner => "the certificate of the signer does not permit a signature",
            PathError::NotAnIssuer => "a certificate cannot issue the certificate below it",
            PathError::UnknownCriticalExtension => {
                "a certificate has a critical extension that is not supported"
            }
            PathError::WrongPurpose => {
                "the extended key usage of a certificate does not permit this use"
            }
        })
    }
}

impl std::error::Error for PathError {}

impl TrustAnchors {
    /// Returns the set of these trusted certificates.
    pub fn new(certificates: impl Into<Vec<Certificate>>) -> Self {
        TrustAnchors(certificates.into())
    }

    /// Looks for a path from `signer` through `others` to a trusted
    /// certificate, and checks each certificate of it at `time`, which is in
    /// seconds after 1970-01-01T00:00:00Z.
    ///
    /// The check covers the signatures, the names, the times,
    /// `basicConstraints`, `keyUsage`, and `extKeyUsage` (RFC 5280, 6.1). It
    /// does not cover revocation. A certificate with a different critical
    /// extension, such as `nameConstraints`, does not pass.
    ///
    /// Returns the path with the signer first and the trusted certificate
    /// last.
    ///
    /// # Errors
    ///
    /// The [`PathError`] of the path that came nearest to its end.
    pub fn path<'c>(
        &'c self,
        signer: &'c Certificate,
        others: &'c [Certificate],
        time: i64,
        verifier: &dyn SignatureVerifier,
    ) -> Result<Vec<&'c Certificate>, PathError> {
        self.path_for(signer, others, time, verifier, Purpose::Document)
    }

    pub(crate) fn path_for<'c>(
        &'c self,
        signer: &'c Certificate,
        others: &'c [Certificate],
        time: i64,
        verifier: &dyn SignatureVerifier,
        purpose: Purpose,
    ) -> Result<Vec<&'c Certificate>, PathError> {
        let permits_signatures = signer.key_usage.is_none_or(|usage| {
            usage.allows(DIGITAL_SIGNATURE) || usage.allows(CONTENT_COMMITMENT)
        });
        if !permits_signatures {
            return Err(PathError::NotASigner);
        }
        let permits_purpose = match purpose {
            Purpose::Document => signer.permits_document_signing(),
            Purpose::Timestamp => signer.stamps_time(),
        };
        if !permits_purpose {
            return Err(PathError::WrongPurpose);
        }
        let mut search = Search {
            anchors: &self.0,
            others,
            time,
            verifier,
            purpose,
            checks: 0,
            failure: (0, PathError::NoTrustedIssuer),
        };
        let mut path = vec![signer];
        match search.extend(&mut path) {
            true => Ok(path),
            false => Err(search.failure.1),
        }
    }
}

struct Search<'c, 'v> {
    anchors: &'c [Certificate],
    others: &'c [Certificate],
    time: i64,
    verifier: &'v dyn SignatureVerifier,
    purpose: Purpose,
    checks: usize,
    failure: (usize, PathError),
}

impl<'c> Search<'c, '_> {
    fn extend(&mut self, path: &mut Vec<&'c Certificate>) -> bool {
        let last = path[path.len() - 1];
        if !(last.not_before..=last.not_after).contains(&self.time) {
            return self.fail(path, PathError::NotValidAtTime);
        }
        if last.has_unknown_critical_extension {
            return self.fail(path, PathError::UnknownCriticalExtension);
        }
        if self.anchors.contains(last) {
            return true;
        }
        if path.len() == MAX_PATH_LEN {
            return false;
        }
        for issuer in self.anchors.iter().chain(self.others) {
            if issuer.subject != last.issuer || path.contains(&issuer) {
                continue;
            }
            if self.checks == MAX_SIGNATURE_CHECKS {
                return false;
            }
            self.checks += 1;
            if let Err(error) = self.issued(issuer, last, path.len() - 1) {
                self.fail(path, error);
                continue;
            }
            path.push(issuer);
            if self.extend(path) {
                return true;
            }
            path.pop();
        }
        false
    }

    fn issued(
        &self,
        issuer: &Certificate,
        subject: &Certificate,
        issuers_below: usize,
    ) -> Result<(), PathError> {
        let constraints = issuer.basic_constraints;
        let is_long_enough = constraints
            .max_path_len
            .is_none_or(|most| issuers_below as u64 <= most);
        let signs_certificates = issuer
            .key_usage
            .is_none_or(|usage| usage.allows(SIGNS_CERTIFICATES));
        if !constraints.is_issuer || !is_long_enough || !signs_certificates {
            return Err(PathError::NotAnIssuer);
        }
        if !self.anchors.contains(issuer) {
            let permits_purpose = match self.purpose {
                Purpose::Document => issuer.permits_document_signing(),
                Purpose::Timestamp => issuer.permits_timestamp_issuer(),
            };
            if !permits_purpose {
                return Err(PathError::WrongPurpose);
            }
        }
        let algorithm = subject
            .algorithm
            .ok_or(PathError::Signature(VerifyError::Unsupported))?;
        self.verifier
            .verify(
                &issuer.public_key,
                algorithm,
                &subject.to_be_signed,
                &subject.signature,
            )
            .map_err(PathError::Signature)
    }

    fn fail(&mut self, path: &[&Certificate], error: PathError) -> bool {
        if path.len() > self.failure.0 {
            self.failure = (path.len(), error);
        }
        false
    }
}
