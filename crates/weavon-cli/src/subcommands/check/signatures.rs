//! `weavon check --signatures`.

use crate::Result;
use std::fmt::Write as _;

use weavon::ast::json::JsonWriter;
use weavon::shared::{civil_date, sha256_hex};
use weavon::{Diagnostic, Severity};
use weavon_trust::{
    AttackClass, BrokenReason, ChangeKind, CheckLimits, CheckOptions, Curve, Finding,
    HashAlgorithm, Integrity, PublicKey, SignatureAlgorithm, SignatureKind, SignatureReport, Trust,
    TrustAnchors, UnverifiedReason, Verdict, check_signatures,
};

use super::Detail;
use super::pdf_file::{failed, limits};
use super::x509::name_text;
use crate::terminal::line_text;

/// Checks each signature of `file`. `trusted` is the file of the trusted
/// certificates.
#[cold]
#[inline(never)]
pub(super) fn check(
    file: &[u8],
    trusted: Option<&str>,
    sandbox: bool,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<Detail> {
    let time = super::current_time()?;
    let anchors = trusted
        .map(|path| super::x509::read_certificates(path, sandbox))
        .transpose()?
        .map(TrustAnchors::new);
    let options = CheckOptions {
        limits: CheckLimits {
            cos: limits(),
            ..CheckLimits::default()
        },
        trust: anchors.as_ref().map(|anchors| Trust { anchors, time }),
        ..CheckOptions::default()
    };
    let reports = check_signatures(file, &options).map_err(failed)?;
    if reports.is_empty() {
        diagnostics.push(Diagnostic::new(
            "W_SIGNATURE_MISSING",
            Severity::Error,
            cold!("The PDF file has no signature."),
        ));
    }
    let mut json = JsonWriter::new();
    let mut text = String::new();
    json.array(|out| {
        for report in &reports {
            let problems = problems(report, time);
            out.item(|out| write_json(out, report, file.len() as u64));
            write_text(&mut text, report, file.len() as u64);
            diagnostics.extend(problems);
        }
    });
    Ok(Detail {
        name: "signatures",
        json: json.into_string(),
        text,
    })
}

fn status(report: &SignatureReport) -> &'static str {
    match report.verdict() {
        Verdict::Valid if matches!(report.trust, Some(Err(_))) => "untrusted",
        Verdict::Valid => "valid",
        Verdict::Changed => "changed",
        Verdict::Broken => "broken",
        _ => "unverified",
    }
}

#[cold]
#[inline(never)]
fn problems(report: &SignatureReport, time: i64) -> Vec<Diagnostic> {
    let field = line_text(&report.field);
    let error = |code: &str, message: String| Diagnostic::new(code, Severity::Error, message);
    let mut found = Vec::new();
    match &report.integrity {
        Integrity::Broken(reason) => found.push(error(
            "W_SIGNATURE_BROKEN",
            say!(
                "The signature {} is not valid because {}.",
                field,
                broken(reason)
            ),
        )),
        Integrity::Unverified(reason) => found.push(error(
            "W_SIGNATURE_UNVERIFIED",
            say!(
                "The signature {} has no result because {}.",
                field,
                unverified(reason)
            ),
        )),
        Integrity::Intact { signer, .. } if report.trust.is_none() => {
            let (first, last) = signer.validity();
            if !(first..=last).contains(&time) {
                found.push(Diagnostic::new(
                    "W_SIGNATURE_CERTIFICATE",
                    Severity::Warning,
                    say!(
                        "The certificate of the signature {} is valid only from {} to {}.",
                        field,
                        utc(first),
                        utc(last)
                    ),
                ));
            }
        }
        _ => {}
    }
    if let Some(Err(reason)) = report.trust {
        found.push(error(
            "W_SIGNATURE_UNTRUSTED",
            say!("The signature {} is not trusted because {}.", display: field, reason),
        ));
    }
    for finding in &report.findings {
        let place = finding
            .page
            .map(|page| weavon_data::wrap_u64(" (page ", page as u64, ")"));
        let class = match finding.kind.class() {
            AttackClass::Hide | AttackClass::Replace | AttackClass::HideAndReplace => say!(
                " This is the shadow attack \"{}\".",
                class_name(finding).replace('_', " ")
            ),
            AttackClass::Structure | AttackClass::Permission => String::new(),
        };
        found.push(error(
            "W_SIGNATURE_CHANGED",
            say!(
                "After the signature {}, {}{}.{}",
                display: field,
                finding.kind,
                place.unwrap_or_default(),
                class
            ),
        ));
    }
    found
}

fn class_name(finding: &Finding) -> &'static str {
    match finding.kind.class() {
        AttackClass::Hide => "hide",
        AttackClass::Replace => "replace",
        AttackClass::HideAndReplace => "hide_and_replace",
        AttackClass::Structure => "structure",
        AttackClass::Permission => "permission",
    }
}

#[inline(never)]
fn broken(reason: &BrokenReason) -> String {
    let text = match reason {
        BrokenReason::ByteRange(error) => return error.to_string(),
        BrokenReason::Dictionary => cold!("its dictionary is damaged"),
        BrokenReason::Padding => cold!("it has data after its end"),
        BrokenReason::Digest => cold!("the signed bytes changed"),
        BrokenReason::Signature => cold!("it does not match the key of its certificate"),
        BrokenReason::Certificate => cold!("it does not have the certificate that it names"),
        BrokenReason::TimestampKey => cold!("its certificate does not permit a time stamp"),
        _ => "it is damaged",
    };
    text.to_owned()
}

#[inline(never)]
fn unverified(reason: &UnverifiedReason) -> String {
    let text = match reason {
        UnverifiedReason::Format => cold!("its format is not supported"),
        UnverifiedReason::Encoding => cold!("its data cannot be read"),
        UnverifiedReason::Algorithm(error) => return error.to_string(),
        _ => "it cannot be read",
    };
    text.to_owned()
}

fn kind_name(kind: SignatureKind) -> &'static str {
    match kind {
        SignatureKind::Certification(_) => "certification",
        SignatureKind::Timestamp => "timestamp",
        _ => "approval",
    }
}

#[inline(never)]
fn algorithm_text(algorithm: SignatureAlgorithm, key: &PublicKey) -> String {
    let hash = |hash| match hash {
        HashAlgorithm::Sha256 => "SHA-256",
        HashAlgorithm::Sha384 => "SHA-384",
        _ => "SHA-512",
    };
    match (algorithm, key) {
        (SignatureAlgorithm::Ed25519, _) => "Ed25519".to_owned(),
        (SignatureAlgorithm::RsaPkcs1(h), _) => say!("RSA PKCS #1 v1.5 with {}", hash(h)),
        (SignatureAlgorithm::RsaPss { hash: h, .. }, _) => say!("RSA-PSS with {}", hash(h)),
        (SignatureAlgorithm::Ecdsa(h), PublicKey::Ecdsa { curve, .. }) => {
            let curve = match curve {
                Curve::P256 => "P-256",
                Curve::P384 => "P-384",
                _ => "P-521",
            };
            say!("ECDSA {} with {}", curve, hash(h))
        }
        _ => "unknown".to_owned(),
    }
}

fn change_text(kind: ChangeKind) -> &'static str {
    match kind {
        ChangeKind::ValidationData => "validation data",
        ChangeKind::Version => "the PDF version",
        ChangeKind::Metadata => "the metadata",
        ChangeKind::Timestamp => "a time stamp",
        ChangeKind::Signature => "a signature",
        ChangeKind::FieldValue => cold!("the value of a form field"),
        ChangeKind::Annotation => "an annotation",
        _ => cold!("a permitted change"),
    }
}

#[inline(never)]
fn utc(unix_seconds: i64) -> String {
    let (year, month, day) = civil_date(unix_seconds.div_euclid(86_400));
    let time = unix_seconds.rem_euclid(86_400).unsigned_abs();
    weavon_data::iso_datetime(year, month, day, time)
}

#[cold]
#[inline(never)]
fn write_text(out: &mut String, report: &SignatureReport, len: u64) {
    let field = line_text(&report.field);
    let kind = kind_name(report.kind);
    let _ = writeln!(out, "{field}: {} ({kind})", status(report));
    if let Integrity::Intact {
        signer,
        algorithm,
        time,
    } = &report.integrity
    {
        let (first, last) = signer.validity();
        let trust = match report.trust {
            None => cold!("not checked against a trusted certificate"),
            Some(Ok(())) => "trusted",
            Some(Err(_)) => "not trusted",
        };
        out.push_str(&say!(
            "  Signer: {}\n  Issuer: {}\n  Certificate: {} to {}, {}\n  Algorithm: {}\n",
            line_text(&name_text(signer.subject())),
            line_text(&name_text(signer.issuer())),
            utc(first),
            utc(last),
            trust,
            algorithm_text(*algorithm, signer.public_key())
        ));
        if let Some(time) = time {
            out.push_str(&say!("  Time stamp: {}\n", utc(*time)));
        }
    }
    if let Some(range) = report.range {
        let [first, second] = range.ranges();
        out.push_str(&say!(
            "  Signed bytes: {} to {} and {} to {} of {}\n",
            display: first.start,
            first.end,
            second.start,
            second.end,
            len
        ));
    }
    let mut changes: Vec<&str> = Vec::new();
    for change in &report.changes {
        let text = change_text(change.kind);
        if !changes.contains(&text) {
            changes.push(text);
        }
    }
    if !changes.is_empty() {
        out.push_str(&say!("  Permitted later changes: {}\n", changes.join(", ")));
    }
}

#[cold]
#[inline(never)]
fn write_json(out: &mut JsonWriter, report: &SignatureReport, len: u64) {
    out.object(|out| {
        out.field_str("field", &report.field)
            .field_str("status", status(report))
            .field_str("kind", kind_name(report.kind));
        match report.range {
            Some(range) => {
                out.field("byte_range", |out| {
                    out.array(|out| {
                        for number in range.numbers() {
                            out.item_u64(number);
                        }
                    });
                })
                .field_bool("covers_file", range.signed_end() == len);
            }
            None => {
                out.field_null("byte_range")
                    .field_bool("covers_file", false);
            }
        }
        match &report.integrity {
            Integrity::Intact {
                signer,
                algorithm,
                time,
            } => {
                let (first, last) = signer.validity();
                out.field_str(
                    "algorithm",
                    &algorithm_text(*algorithm, signer.public_key()),
                )
                .field_opt_str("timestamp", time.map(utc).as_deref())
                .field("certificate", |out| {
                    out.object(|out| {
                        out.field_str("subject", &name_text(signer.subject()))
                            .field_str("issuer", &name_text(signer.issuer()))
                            .field_str("not_before", &utc(first))
                            .field_str("not_after", &utc(last))
                            .field_str("sha256", &sha256_hex(signer.der()));
                        match &report.trust {
                            None => out.field_null("trusted"),
                            Some(trust) => out.field_bool("trusted", trust.is_ok()),
                        };
                    });
                });
            }
            Integrity::Broken(reason) => {
                out.field_str("reason", &broken(reason));
            }
            Integrity::Unverified(reason) => {
                out.field_str("reason", &unverified(reason));
            }
            _ => {}
        }
        out.field("findings", |out| {
            out.array(|out| {
                for finding in &report.findings {
                    out.item(|out| {
                        out.object(|out| {
                            out.field_str("class", class_name(finding))
                                .field_str("message", &finding.kind.to_string());
                            write_place(out, finding.page, finding.object);
                        });
                    });
                }
            });
        })
        .field("changes", |out| {
            out.array(|out| {
                for change in &report.changes {
                    out.item(|out| {
                        out.object(|out| {
                            out.field_str("message", change_text(change.kind));
                            write_place(out, change.page, change.object);
                        });
                    });
                }
            });
        });
    });
}

#[inline(never)]
pub(super) fn write_place(
    out: &mut JsonWriter,
    page: Option<usize>,
    object: Option<weavon_cos::ObjRef>,
) {
    if let Some(page) = page {
        out.field_usize("page", page);
    }
    if let Some(object) = object {
        out.field_u64("object", object.num.into());
    }
}
