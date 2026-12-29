//! Bind a proof result to the exact PDF, inventory, reference set and policy.

use crate::{
    Digest32, Error, Fuel, Result,
    protocol::{digest, field, number, object, text},
};
use alloc::{format, string::String, vec::Vec};
use weavon_base::{
    hash::Sha256,
    json::{JsonKind, JsonRef, JsonValue},
};

/// The certificate claim for glyph evidence.
#[derive(Debug, PartialEq, Eq)]
pub enum ClaimKind {
    /// An observation of the correspondence between outlines and text.
    GlyphMappingEvidence,
}

/// The population counted by a glyph mapping certificate.
#[derive(Debug, PartialEq, Eq)]
pub enum CoverageUnit {
    /// Each visible occurrence, including abstentions.
    Glyph,
}

/// Observations and separate findings from one verified bundle.
#[derive(Debug)]
pub struct Evidence {
    /// The claim bound to the artifact.
    pub claim: ClaimKind,
    /// Unit of both counts.
    pub unit: CoverageUnit,
    /// Occurrences with a decisive comparison.
    pub covered: u64,
    /// Occurrences in the text show inventory.
    pub total: u64,
    /// Rule and occurrence identifier.
    pub findings: Vec<(String, String)>,
}

fn require(ok: bool) -> Result<()> {
    ok.then_some(()).ok_or(Error::InvalidMessage)
}

fn array_len(value: JsonRef<'_>) -> Result<usize> {
    match value.kind() {
        JsonKind::Array(n) => Ok(n),
        _ => Err(Error::InvalidMessage),
    }
}

fn item(value: JsonRef<'_>, index: usize) -> Result<JsonRef<'_>> {
    value.element(index).ok_or(Error::InvalidMessage)
}

pub(crate) fn reject_verdict(value: JsonRef<'_>) -> Result<()> {
    match value.kind() {
        JsonKind::Object(n) => {
            for i in 0..n {
                let (key, child) = value.field(i).ok_or(Error::InvalidMessage)?;
                require(!matches!(
                    key,
                    "verdict"
                        | "passed"
                        | "valid"
                        | "status"
                        | "is_valid"
                        | "checked"
                        | "accepted"
                        | "ok"
                        | "pass"
                        | "outcome"
                        | "decision"
                        | "verified"
                        | "proof_status"
                        | "checker_verdict"
                ))?;
                reject_verdict(child)?;
            }
        }
        JsonKind::Array(n) => {
            for i in 0..n {
                reject_verdict(item(value, i)?)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn check_outlines(rows: JsonRef<'_>) -> Result<usize> {
    let count = array_len(rows)?;
    let mut last = None;
    let mut references = None;
    for i in 0..count {
        let row = item(rows, i)?;
        object(row, 2)?;
        let key = digest(row, "outline_sha256")?;
        require(last.is_none_or(|prev| prev < key))?;
        last = Some(key);
        let distances = field(row, "distances")?;
        let n = array_len(distances)?;
        require(n > 0 && *references.get_or_insert(n) == n)?;
        for j in 0..n {
            let tuple = item(distances, j)?;
            require(array_len(tuple)? == 4)?;
            for k in 0..4 {
                let JsonKind::Number(value) = item(tuple, k)?.kind() else {
                    return Err(Error::InvalidMessage);
                };
                require(value.parse::<u16>().is_ok_and(|v| v <= 1000))?;
            }
        }
    }
    Ok(count)
}

fn population(
    artifact: JsonRef<'_>,
    inventory: JsonRef<'_>,
    fuel: &mut Fuel,
) -> Result<(u64, u64)> {
    let count = check_outlines(field(artifact, "glyphs")?)?;
    let occurrences = field(artifact, "occurrences")?;
    let total = array_len(inventory)?;
    require(array_len(occurrences)? == total)?;
    let mut seen = weavon_base::alloc_zeroed_bounded(count, fuel)?;
    let mut covered = 0;
    for i in 0..total {
        let shown = item(inventory, i)?;
        object(shown, 3)?;
        let code = text(shown, "code")?;
        require(code.len() % 2 == 0 && code.bytes().all(|b| b.is_ascii_hexdigit()))?;
        require(matches!(field(shown, "text")?.kind(), JsonKind::String(_)))?;
        let row = item(occurrences, i)?;
        object(row, 2)?;
        let id = text(row, "occurrence_id")?;
        require(id == format!("g{i}") && text(shown, "occurrence_id")? == id)?;
        if row.get("glyph").is_some() {
            let index = usize::try_from(number(row, "glyph")?).map_err(|_| Error::Overflow)?;
            *seen.get_mut(index).ok_or(Error::InvalidMessage)? = 1;
            covered += 1;
        } else {
            text(row, "unavailable")?;
        }
    }
    require(!seen.contains(&0))?;
    Ok((covered, total as u64))
}

fn raw<'a>(body: &'a [u8], value: JsonRef<'_>) -> Result<&'a [u8]> {
    body.get(value.source_range().ok_or(Error::InvalidMessage)?)
        .ok_or(Error::InvalidMessage)
}

fn check_binding(
    cert: JsonRef<'_>,
    artifact: JsonRef<'_>,
    inputs: [(&str, Digest32, Option<usize>); 5],
) -> Result<()> {
    let binding = field(cert, "evidence")?;
    object(binding, 6)?;
    require(
        text(binding, "kind")? == "digest_binding"
            && text(binding, "proof_profile")? == "pdf.glyph-v1"
            && text(binding, "artifact_schema")? == "weavon.glyph_evidence",
    )?;
    let bound = field(binding, "bound_digests")?;
    let files = field(cert, "inputs")?;
    require(array_len(files)? == 4 && array_len(bound)? == 5)?;
    for (i, (role, expected, length)) in inputs.into_iter().enumerate() {
        let file = if i == 4 {
            field(cert, "output")?
        } else {
            item(files, i)?
        };
        object(file, 4)?;
        let pin = item(bound, i)?;
        object(pin, 2)?;
        let size = number(file, "byte_size")?;
        require(
            text(file, "role")? == role
                && text(file, "artifact_id")? == role
                && text(pin, "label")? == role,
        )?;
        if digest(pin, "digest_sha256")? != expected
            || digest(file, "digest_sha256")? != expected
            || length.is_some_and(|n| size != n as u64)
            || (i < 4 && digest(artifact, role)? != expected)
            || (i == 4
                && (digest(binding, "artifact_digest_sha256")? != expected
                    || number(binding, "artifact_bytes")? != size))
        {
            return Err(Error::DigestMismatch);
        }
    }
    Ok(())
}

/// Validate the single certificate and artifact in a result envelope. The
/// session checks the envelope digest against the PDF and transcript together.
pub fn verify(
    body: &[u8],
    pdf: &[u8],
    pins: (Digest32, Digest32),
    fuel: &mut Fuel,
) -> Result<Evidence> {
    let doc = JsonValue::parse_spanned(body, fuel)?;
    let bundles = field(doc.root(), "glyphs")?;
    require(array_len(bundles)? == 1)?;
    let bundle = item(bundles, 0)?;
    object(bundle, 4)?;
    reject_verdict(bundle)?;
    let cert = field(bundle, "certificate")?;
    let artifact = field(bundle, "evidence")?;
    let inventory = field(bundle, "inventory")?;
    object(cert, 12)?;
    object(artifact, 8)?;
    require(
        text(cert, "schema")? == "weavon.certificate"
            && text(cert, "schema_version")? == "1.1"
            && text(cert, "claim")? == "glyph_mapping_evidence"
            && text(artifact, "schema")? == "weavon.glyph_evidence"
            && text(artifact, "schema_version")? == "1.0",
    )?;
    for key in ["certificate_id", "producer", "checker_version"] {
        text(cert, key)?;
    }
    let output = raw(body, artifact)?;
    let shown = raw(body, inventory)?;
    fuel.step(pdf.len() + output.len() + shown.len())?;
    let source = Sha256::digest(pdf);
    let population_hash = Sha256::digest(shown);
    check_binding(
        cert,
        artifact,
        [
            ("source_pdf", source, Some(pdf.len())),
            ("text_show_inventory", population_hash, Some(shown.len())),
            ("references", pins.1, None),
            ("normalization", pins.0, None),
            ("glyph_evidence", Sha256::digest(output), Some(output.len())),
        ],
    )?;
    let revision = field(cert, "revision")?;
    let policy = field(cert, "policy")?;
    object(revision, 2)?;
    object(policy, 3)?;
    const REVISION_ID: &str = "pdf";
    let tree = format!(r#"{{"source_pdf":"{source}"}}"#);
    require(
        text(revision, "revision_id")? == REVISION_ID
            && digest(revision, "source_tree_digest_sha256")? == Sha256::digest(tree.as_bytes())
            && digest(policy, "policy_digest_sha256")? == pins.0
            && text(policy, "policy_id")? == "pdf.glyph_policy_v1"
            && text(policy, "policy_version")? == "1.0.0",
    )?;
    let (supported, total) = population(artifact, inventory, fuel)?;
    let coverage = field(cert, "coverage")?;
    object(coverage, 6)?;
    let covered = number(coverage, "covered")?;
    require(
        text(coverage, "unit")? == "glyph"
            && number(coverage, "total")? == total
            && covered <= supported
            && text(coverage, "population_source")? == "text_show_inventory"
            && digest(coverage, "population_digest")? == population_hash
            && text(coverage, "applicability")?
                == if total == 0 {
                    "feature_absent_in_input"
                } else {
                    "applicable"
                },
    )?;
    let rows = field(bundle, "findings")?;
    let mut findings = Vec::new();
    for i in 0..array_len(rows)? {
        let row = item(rows, i)?;
        object(row, 2)?;
        let rule = text(row, "rule")?;
        let id = text(row, "occurrence_id")?;
        let index = id
            .strip_prefix('g')
            .and_then(|n| n.parse::<usize>().ok())
            .ok_or(Error::InvalidMessage)?;
        require(
            id == text(item(inventory, index)?, "occurrence_id")?
                && !rule.chars().any(char::is_control),
        )?;
        fuel.reserve(rule.len() + id.len() + core::mem::size_of::<(String, String)>())?;
        findings.push((String::from(rule), String::from(id)));
    }
    Ok(Evidence {
        claim: ClaimKind::GlyphMappingEvidence,
        unit: CoverageUnit::Glyph,
        covered,
        total,
        findings,
    })
}
