use weavon_cos::{
    CosDoc, CosError, CosLimits, Dict, Name, ObjRef, Object, XrefEntry, is_whitespace,
};

use crate::asn1::{definite, oid};
use crate::budget::{Budget, Step};
use crate::byte_range::{ByteRangeError, ContentsSpan, ValidByteRange};
use crate::cms::{CmsError, SignedData, TimeStamp};
use crate::crypto::{BuiltinVerifier, SignatureVerifier, VerifyError};
use crate::diff::diff;
use crate::error::{Result, TrustError};
use crate::form::{Field, certification, fields, rules};
use crate::report::{
    BrokenReason, FindingKind, Integrity, SignatureKind, SignatureReport, UnverifiedReason,
};
use crate::revision;
use crate::span::{only_value, string_bytes};
use crate::x509::{Certificate, TrustAnchors};

/// The limits of [`check_signatures`].
#[derive(Debug, Clone)]
pub struct CheckLimits {
    /// The limits of each read of the PDF file. The check reads no damaged
    /// file, so [`CosLimits::max_repair_len`] has no effect.
    pub cos: CosLimits,
    /// The most updates of the file.
    pub max_revisions: usize,
    /// The most signatures of the file.
    pub max_signatures: usize,
    /// The most numbers, names, strings and other values of PDF objects that
    /// the check reads to find the signatures, and that it reads for each
    /// signature. One byte of an appearance stream counts as one value.
    pub max_values: usize,
}

impl Default for CheckLimits {
    fn default() -> Self {
        CheckLimits {
            cos: CosLimits::default(),
            max_revisions: 256,
            max_signatures: 256,
            max_values: 1 << 26,
        }
    }
}

/// The issuers that a user trusts, and the time at which the certificates
/// must be valid.
#[derive(Debug, Clone, Copy)]
pub struct Trust<'a> {
    /// The trusted certificates.
    pub anchors: &'a TrustAnchors,
    /// The time in seconds after 1970-01-01T00:00:00Z.
    pub time: i64,
}

/// The settings of [`check_signatures`].
#[derive(Clone)]
pub struct CheckOptions<'a> {
    /// The limits.
    pub limits: CheckLimits,
    /// The signature algorithms. The default is [`BuiltinVerifier`].
    pub verifier: &'a dyn SignatureVerifier,
    /// The trusted issuers, for [`SignatureReport::trust`].
    pub trust: Option<Trust<'a>>,
}

impl Default for CheckOptions<'_> {
    fn default() -> Self {
        CheckOptions {
            limits: CheckLimits::default(),
            verifier: &BuiltinVerifier,
            trust: None,
        }
    }
}

struct Found {
    field: String,
    field_object: ObjRef,
    object: Option<ObjRef>,
    dict: Dict,
    offset: Option<u64>,
}

/// Checks each signature of a PDF file, and compares the file with the
/// state that each signature signed.
///
/// The check also finds a signature that a later update removed. It returns
/// the signatures in the order of their fields, the ones of the first
/// states of the file first.
///
/// # Errors
///
/// [`TrustError::Cos`](crate::TrustError::Cos) for a file that is not a PDF
/// file, for an encrypted file, and for a file with no signature that is
/// damaged. [`TrustError::Limit`](crate::TrustError::Limit) when the file
/// passes a limit. A signature that is not valid is not an error.
pub fn check_signatures(file: &[u8], options: &CheckOptions<'_>) -> Result<Vec<SignatureReport>> {
    let limits = &options.limits;
    let ends = revision::ends(file, limits)?;
    let mut found: Vec<Found> = Vec::new();
    let mut budget = Budget::new(limits.max_values);
    for &end in ends.iter().filter(|&&end| end < file.len()) {
        let source = revision::prefix(file, end);
        let Ok(doc) = CosDoc::open(&source, revision::strict(&limits.cos)) else {
            continue;
        };
        let collected = collect(&doc, limits, &mut budget, &mut found);
        let collected = budget.unless_damaged(collected);
        budget.explain(collected)?;
    }
    let source = revision::prefix(file, file.len());
    let newest = match CosDoc::open(&source, revision::strict(&limits.cos)) {
        Ok(doc) => {
            let mut collected = collect(&doc, limits, &mut budget, &mut found).map(Some);
            if !found.is_empty() {
                collected = budget.unless_damaged(collected).map(Option::flatten);
            }
            budget.explain(collected)?.map(|()| doc)
        }
        Err(CosError::Malformed { .. }) if !found.is_empty() => None,
        Err(error) => return Err(error.into()),
    };
    let places: Vec<_> = found
        .iter()
        .map(|signature| signed_range(file, signature))
        .collect();
    let first_end = places
        .iter()
        .flatten()
        .map(|(range, _)| range.signed_end() as usize)
        .min();
    let updates = Updates {
        newest: newest.as_ref(),
        last_irregular: match first_end {
            Some(end) => revision::last_irregular_update(file, end, &ends, &limits.cos)?,
            None => None,
        },
    };
    found
        .iter()
        .zip(places)
        .map(|(signature, place)| report(file, &updates, signature, place, options))
        .collect()
}

struct Updates<'d, 's> {
    newest: Option<&'d CosDoc<'s>>,
    last_irregular: Option<usize>,
}

type SignedPlace = std::result::Result<(ValidByteRange, Vec<u8>), BrokenReason>;

fn collect(
    doc: &CosDoc<'_>,
    limits: &CheckLimits,
    budget: &mut Budget,
    found: &mut Vec<Found>,
) -> Step<()> {
    for field in fields(doc, budget)? {
        let own_value = field.dict.get(b"V");
        if !field.is(b"Sig") || own_value.is_none() {
            continue;
        }
        let Some(dict) = budget.dict(doc, own_value)? else {
            continue;
        };
        let object = own_value.and_then(Object::as_reference);
        let offset = object.and_then(|r| match doc.xref_entry(r.num) {
            Some(XrefEntry::InUse { offset, .. }) => Some(offset),
            _ => None,
        });
        let is_known = |other: &Found| (other.offset, other.field_object) == (offset, field.r);
        if !found.iter().any(is_known) {
            if found.len() == limits.max_signatures {
                return Err(budget.fail(TrustError::Limit("max_signatures")));
            }
            found.push(Found {
                field: field.name.to_string(),
                field_object: field.r,
                object,
                dict,
                offset,
            });
        }
    }
    Ok(())
}

fn report(
    file: &[u8],
    updates: &Updates<'_, '_>,
    signature: &Found,
    place: SignedPlace,
    options: &CheckOptions<'_>,
) -> Result<SignatureReport> {
    let mut report = SignatureReport {
        field: signature.field.clone(),
        object: signature.object,
        kind: SignatureKind::Approval,
        range: None,
        integrity: Integrity::Broken(BrokenReason::Dictionary),
        trust: None,
        findings: Vec::new(),
        changes: Vec::new(),
    };
    let is_timestamp = signature.dict.has_name(b"SubFilter", b"ETSI.RFC3161");
    if is_timestamp || signature.dict.has_name(b"Type", b"DocTimeStamp") {
        report.kind = SignatureKind::Timestamp;
    }
    let (range, contents) = match place {
        Ok(found) => found,
        Err(reason) => {
            report.integrity = Integrity::Broken(reason);
            return Ok(report);
        }
    };
    report.range = Some(range);
    let (integrity, certificates) = integrity(file, signature, &range, &contents, options);
    report.integrity = integrity;
    if let (Integrity::Intact { signer, time, .. }, Some(trust)) =
        (&report.integrity, options.trust)
    {
        let time = time.unwrap_or(trust.time);
        let purpose = match report.kind {
            SignatureKind::Timestamp => crate::x509::Purpose::Timestamp,
            SignatureKind::Approval | SignatureKind::Certification(_) => {
                crate::x509::Purpose::Document
            }
        };
        let path = trust
            .anchors
            .path_for(signer, &certificates, time, options.verifier, purpose);
        report.trust = Some(path.map(|_| ()));
    }
    let mut budget = Budget::new(options.limits.max_values);
    let compared = later_changes(file, updates, signature, options, &mut report, &mut budget);
    let compared = budget.unless_damaged(compared);
    if budget.explain(compared)?.is_none() {
        report.add(FindingKind::Unreadable);
    }
    Ok(report)
}

fn signed_range(file: &[u8], signature: &Found) -> SignedPlace {
    let malformed = BrokenReason::Dictionary;
    let offset = signature
        .offset
        .and_then(|offset| usize::try_from(offset).ok())
        .ok_or(malformed)?;
    let place = only_value(file, offset, b"Contents").ok_or(malformed)?;
    only_value(file, offset, b"ByteRange").ok_or(malformed)?;
    let contents = string_bytes(&file[place.clone()]);
    let same_value = signature
        .dict
        .get(b"Contents")
        .and_then(Object::as_string)
        .is_some_and(|string| string.bytes == contents);
    let span = ContentsSpan::of_hex_string(place.start as u64, &file[place])
        .filter(|_| same_value)
        .ok_or(malformed)?;
    let items = signature.dict.get(b"ByteRange").and_then(Object::as_array);
    let items = items.unwrap_or_default().iter();
    let numbers: Option<Vec<i64>> = items.map(Object::as_int).collect();
    let numbers = numbers
        .and_then(|numbers| <[i64; 4]>::try_from(numbers).ok())
        .ok_or(BrokenReason::ByteRange(ByteRangeError::NotFourIntegers))?;
    let range =
        ValidByteRange::new(numbers, file.len() as u64, span).map_err(BrokenReason::ByteRange)?;
    Ok((range, contents))
}

fn integrity(
    file: &[u8],
    signature: &Found,
    range: &ValidByteRange,
    contents: &[u8],
    options: &CheckOptions<'_>,
) -> (Integrity, Vec<Certificate>) {
    let unverified = |reason| (Integrity::Unverified(reason), Vec::new());
    let format = signature.dict.get_name(b"SubFilter").map(Name::as_bytes);
    let is_timestamp = format == Some(b"ETSI.RFC3161");
    let is_detached = matches!(
        format,
        Some(b"adbe.pkcs7.detached" | b"ETSI.CAdES.detached")
    );
    if !is_timestamp && !is_detached {
        return unverified(UnverifiedReason::Format);
    }
    let encoding = UnverifiedReason::Encoding;
    let Ok((der, len)) = definite(contents) else {
        return unverified(encoding);
    };
    if contents[len..].iter().any(|&byte| byte != 0) {
        return (Integrity::Broken(BrokenReason::Padding), Vec::new());
    }
    let Ok(signed) = SignedData::from_der(&der) else {
        return unverified(encoding);
    };
    let message: Vec<u8> = range
        .ranges()
        .map(|part| &file[part.start as usize..part.end as usize])
        .concat();
    let verifier = options.verifier;
    let found = match (&signed.content, is_timestamp) {
        (None, false) => signed
            .verify(oid::DATA, &message, verifier)
            .map(|signer| (signer, None)),
        (Some(token), true) => match TimeStamp::from_der(token) {
            Err(_) => return unverified(encoding),
            Ok(TimeStamp { hash: None, .. }) => {
                return unverified(UnverifiedReason::Algorithm(VerifyError::Unsupported));
            }
            Ok(TimeStamp {
                hash: Some(hash),
                digest,
                time,
            }) => match hash.digest(&message) == digest {
                true => signed
                    .verify(oid::TST_INFO, token, verifier)
                    .map(|signer| (signer, Some(time))),
                false => Err(CmsError::WrongDigest),
            },
        },
        _ => return unverified(encoding),
    };
    let integrity = match found {
        Ok((signer, Some(_))) if !signer.certificate.stamps_time() => {
            Integrity::Broken(BrokenReason::TimestampKey)
        }
        Ok((signer, time)) => Integrity::Intact {
            signer: Box::new(signer.certificate),
            algorithm: signer.algorithm,
            time,
        },
        Err(CmsError::WrongDigest) => Integrity::Broken(BrokenReason::Digest),
        Err(CmsError::Verify(VerifyError::Invalid)) => Integrity::Broken(BrokenReason::Signature),
        Err(CmsError::Verify(error)) => Integrity::Unverified(UnverifiedReason::Algorithm(error)),
        Err(CmsError::WrongCertificate) => Integrity::Broken(BrokenReason::Certificate),
        Err(CmsError::WrongContentType) => Integrity::Unverified(encoding),
    };
    (integrity, signed.path_certificates)
}

fn later_changes(
    file: &[u8],
    updates: &Updates<'_, '_>,
    signature: &Found,
    options: &CheckOptions<'_>,
    report: &mut SignatureReport,
    budget: &mut Budget,
) -> Step<()> {
    let limits = &options.limits;
    let signed_end = report.range.map_or(0, |range| range.signed_end() as usize);
    let source = revision::prefix(file, signed_end);
    let signed = budget.keep(CosDoc::open(&source, revision::strict(&limits.cos)))?;
    let signed_fields = fields(&signed, budget)?;
    let is_signed_field = |field: &Field| {
        field.r == signature.field_object
            && field.value.as_deref().and_then(Object::as_reference) == signature.object
    };
    if !revision::ends_with_eof(&signed) || !signed_fields.iter().any(is_signed_field) {
        report.add(FindingKind::Unreadable);
        return Ok(());
    }
    if report.kind == SignatureKind::Approval
        && let Some(permission) = certification(&signed, &signature.dict, budget)?
    {
        report.kind = SignatureKind::Certification(permission);
    }
    if file[signed_end..].iter().all(|&byte| is_whitespace(byte)) {
        return Ok(());
    }
    let Some(newest) = updates.newest else {
        report.add(FindingKind::Unreadable);
        return Ok(());
    };
    let is_irregular = updates.last_irregular.is_some_and(|end| end > signed_end);
    if is_irregular || !revision::ends_with_eof(newest) {
        report.add(FindingKind::StrayBytes);
    }
    if !revision::continues(&signed, newest) {
        report.add(FindingKind::NotAnUpdate);
    } else if revision::has_hybrid_update(&signed, newest) {
        report.add(FindingKind::HybridUpdate);
    }
    let mut rules = rules(&signed, &signed_fields, signature.field_object, budget)?;
    if let SignatureKind::Certification(own) = report.kind {
        rules.permission = Some(rules.permission.map_or(own, |other| other.min(own)));
    }
    let (findings, changes) = budget.keep(diff(file, &signed, newest, rules, limits))?;
    report.findings.extend(findings);
    report.changes = changes;
    Ok(())
}
