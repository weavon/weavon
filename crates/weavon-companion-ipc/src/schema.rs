//! The operations and result envelopes of companion-ipc-v1.

use alloc::{string::String, vec::Vec};
use weavon_base::{
    Fuel,
    hash::Digest32,
    json::{JsonKind, JsonRef, JsonValue},
};

use crate::{
    Error, Result,
    protocol::{Grant, JobMeta, Peer, digest, field, number, object, push_hex, push_u64, text},
};

/// The operation named on the wire. Command aliases never enter this set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    /// Decode one coded PDF stage.
    PdfBrotli,
    /// Generate glyph evidence against the supplied references.
    PdfGlyphs,
    /// Check an invoice against its signed rule closure.
    InvoiceXml,
    /// Apply dated amendments to a baseline.
    CurrentConsolidate,
    /// Read a chart panel and its axes.
    ChartExtract,
    /// Propose edits for a new reporting period.
    ReportRollover,
    /// Check the declared calculation relationships of an inline filing.
    IxbrlCheck,
    /// Recalculate workbook dependencies.
    XlsxCalculate,
}

impl Operation {
    const ALL: [Self; 8] = [
        Self::PdfBrotli,
        Self::PdfGlyphs,
        Self::InvoiceXml,
        Self::CurrentConsolidate,
        Self::ChartExtract,
        Self::ReportRollover,
        Self::IxbrlCheck,
        Self::XlsxCalculate,
    ];

    const NAMES: [&'static str; 8] = [
        "pdf.brotli",
        "pdf.glyphs",
        "invoice.xml",
        "current.consolidate",
        "chart.extract",
        "report.rollover",
        "ixbrl.check",
        "xlsx.calculate",
    ];
    const LIMITS: [(u16, u16); 8] = [
        (16, 256),
        (256, 32),
        (256, 8),
        (32, 32),
        (16, 8),
        (32, 8),
        (64, 16),
        (128, 32),
    ];
    const RESULT_KEYS: [&'static str; 8] = [
        "",
        "glyphs",
        "findings",
        "amendments",
        "panels",
        "edits",
        "relationships",
        "cells",
    ];

    /// The stable operation identifier.
    pub const fn name(self) -> &'static str {
        Self::NAMES[self as usize]
    }

    /// The only peer that may advertise this operation.
    pub const fn owner(self) -> Peer {
        match self {
            Self::PdfGlyphs => Peer::Proof,
            _ => Peer::Press,
        }
    }

    /// Schema revision negotiated for both the request and result.
    pub const fn schema(self) -> u64 {
        1
    }

    /// Maximum request and result body sizes, in bytes, before host limits.
    pub const fn limits(self) -> (u64, u64) {
        let (input, output) = Self::LIMITS[self as usize];
        ((input as u64) << 20, (output as u64) << 20)
    }

    #[inline(never)]
    pub(crate) fn check_result(self, body: &[u8], input: Digest32, grant: Grant) -> Result<()> {
        if self == Self::PdfBrotli {
            return Ok(());
        }
        let mut fuel = Fuel::new(
            usize::try_from(grant.bytes)
                .unwrap_or(usize::MAX)
                .min(128 << 20),
            usize::try_from(grant.steps).unwrap_or(usize::MAX),
            usize::from(grant.depth).min(64),
        );
        let doc = JsonValue::parse_bytes(body, &mut fuel)?;
        let root = doc.root();
        object(root, 4)?;
        if text(root, "op")? != self.name() || number(root, "schema")? != self.schema() {
            return Err(Error::VersionMismatch);
        }
        if digest(root, "input_sha256")? != input {
            return Err(Error::DigestMismatch);
        }
        let rows = field(root, Self::RESULT_KEYS[self as usize])?;
        let JsonKind::Array(count) = rows.kind() else {
            return Err(Error::InvalidMessage);
        };
        for i in 0..count {
            let row = rows.element(i).ok_or(Error::InvalidMessage)?;
            if self == Self::PdfGlyphs {
                crate::glyph::reject_verdict(row)?;
            }
            if !matches!(row.kind(), JsonKind::Object(1..)) {
                return Err(Error::InvalidMessage);
            }
        }
        Ok(())
    }
}

/// Read a signed descriptor. Each operation maps to one integer schema revision.
pub fn descriptor(peer: Peer, bytes: &[u8]) -> Result<Vec<Operation>> {
    Ok(signed_operations(peer, bytes)?.ops)
}

/// Operations and optional signed invoice closure in a companion descriptor.
#[derive(Debug)]
pub struct SignedOperations {
    /// Methods this installation may negotiate.
    pub ops: Vec<Operation>,
    invoice: Option<(String, Digest32, u64)>,
    /// Exact signed edition and stage configuration for press.
    pub invoice_policy: Option<InvoicePolicy>,
    /// The policy and reference digests pinned by proof, in that order.
    pub glyphs: Option<(Digest32, Digest32)>,
}

impl SignedOperations {
    /// The invoice closure authorized by the signer, independently of the job.
    pub fn invoice(&self) -> Result<crate::records::InvoiceDescriptor<'_>> {
        let (scenario, closure_sha256, size) =
            self.invoice.as_ref().ok_or(Error::DescriptorMismatch)?;
        Ok(crate::records::InvoiceDescriptor {
            scenario,
            closure_sha256: *closure_sha256,
            declared_closure_bytes: *size,
        })
    }
}

/// Decode the descriptor of a verified native pack.
#[inline(never)]
pub fn signed_operations(peer: Peer, bytes: &[u8]) -> Result<SignedOperations> {
    if bytes.len() > crate::frame::MAX_HEADER {
        return Err(Error::HeaderLength);
    }
    let doc = JsonValue::parse_spanned(bytes, &mut Fuel::new(65536, 65536, 4))?;
    let root = doc.root();
    let closure = root.get("invoice");
    let glyphs = root.get("glyphs");
    object(
        root,
        2 + usize::from(closure.is_some()) + usize::from(glyphs.is_some()),
    )?;
    if text(root, "protocol")? != crate::protocol::PROTOCOL {
        return Err(Error::VersionMismatch);
    }
    let ops = field(root, "ops")?;
    let JsonKind::Object(count @ 1..=8) = ops.kind() else {
        return Err(Error::UnsupportedOperation);
    };
    let mut result = Vec::new();
    for i in 0..count {
        let (key, _) = ops.field(i).ok_or(Error::InvalidManifest)?;
        let op = Operation::ALL
            .into_iter()
            .find(|op| op.name() == key && op.owner() == peer)
            .ok_or(Error::UnsupportedOperation)?;
        if number(ops, key)? != op.schema() {
            return Err(Error::VersionMismatch);
        }
        result.push(op);
    }
    let mut invoice_policy = None;
    let invoice = if let Some(data) = closure {
        if !result.contains(&Operation::InvoiceXml) {
            return Err(Error::UnsupportedOperation);
        }
        if data.kind() != JsonKind::Object(3) {
            invoice_policy = Some(InvoicePolicy::parse(data, bytes)?);
        }
        let name = text(data, "scenario")?;
        crate::records::check_name(name)?;
        let size = number(data, "closure_bytes")?;
        if size == 0 || size > Operation::InvoiceXml.limits().0 {
            return Err(Error::BodyLimit);
        }
        Some((String::from(name), digest(data, "closure_sha256")?, size))
    } else {
        None
    };
    let glyphs = if let Some(data) = glyphs {
        if !result.contains(&Operation::PdfGlyphs) {
            return Err(Error::UnsupportedOperation);
        }
        object(data, 2)?;
        Some((
            digest(data, "policy_sha256")?,
            digest(data, "references_sha256")?,
        ))
    } else {
        None
    };
    Ok(SignedOperations {
        glyphs,
        invoice_policy,
        ops: result,
        invoice,
    })
}

pub(crate) fn check_ops(header: JsonRef<'_>, ops: &[Operation]) -> Result<()> {
    let advertised = field(header, "ops")?;
    if advertised.kind() != JsonKind::Object(ops.len()) {
        return Err(Error::UnsupportedOperation);
    }
    for op in ops {
        let schema = number(advertised, op.name()).map_err(|_| Error::UnsupportedOperation)?;
        if schema != op.schema() {
            return Err(Error::VersionMismatch);
        }
    }
    Ok(())
}

/// A host request. The metadata selects the operation and its peer.
#[derive(Debug, Clone, Copy)]
pub struct Request<'a> {
    /// Typed parameters of this operation.
    pub meta: JobMeta<'a>,
    /// Input bytes and any verified records.
    pub body: &'a [u8],
    /// The host's resource grant.
    pub grant: Grant,
}

#[inline(never)]
fn push_key(out: &mut String, first: bool, key: &str) {
    if !first {
        out.push(',');
    }
    out.push('"');
    out.push_str(key);
    out.push_str(r#"":"#);
}

#[inline(never)]
fn push_str_field(out: &mut String, first: bool, key: &str, value: &str) -> Result<()> {
    check_quoted(value)?;
    push_key(out, first, key);
    out.push('"');
    out.push_str(value);
    out.push('"');
    Ok(())
}

#[inline(never)]
fn push_digest_field(out: &mut String, first: bool, key: &str, value: Digest32) {
    push_key(out, first, key);
    out.push('"');
    push_hex(out, value);
    out.push('"');
}

#[inline(never)]
fn push_num_field(out: &mut String, first: bool, key: &str, value: u64) {
    push_key(out, first, key);
    push_u64(out, value);
}

impl Request<'_> {
    /// Encode the first job of a one-shot session.
    pub fn header(self) -> Result<String> {
        use JobMeta::*;
        let op = self.meta.operation();
        let Grant {
            max_out,
            bytes,
            steps,
            depth,
            ms,
        } = self.grant;
        let mut out = String::with_capacity(192);
        out.push_str(r#"{"t":"job","id":1"#);
        push_str_field(&mut out, false, "op", op.name())?;
        for (key, value) in [
            ("schema", op.schema()),
            ("max_out", max_out),
            ("bytes", bytes),
            ("steps", steps),
            ("depth", u64::from(depth)),
            ("ms", ms),
        ] {
            push_num_field(&mut out, false, key, value);
        }
        out.push_str(r#","meta":{"#);
        match self.meta {
            PdfBrotli => {}
            PdfGlyphs {
                policy_sha256,
                references_sha256,
                transcript_bytes,
            } => {
                push_digest_field(&mut out, true, "policy_sha256", policy_sha256);
                push_digest_field(&mut out, false, "references_sha256", references_sha256);
                push_num_field(&mut out, false, "transcript_bytes", transcript_bytes);
            }
            InvoiceXml(m) => {
                push_str_field(&mut out, true, "scenario", m.scenario)?;
                push_digest_field(&mut out, false, "closure_sha256", m.closure_sha256);
                push_num_field(&mut out, false, "closure_bytes", m.closure_bytes);
            }
            CurrentConsolidate { as_of } => push_str_field(&mut out, true, "as_of", as_of)?,
            ChartExtract { panel } => push_num_field(&mut out, true, "panel", u64::from(panel)),
            ReportRollover {
                period,
                workbook_sha256,
            } => {
                push_str_field(&mut out, true, "period", period)?;
                push_digest_field(&mut out, false, "workbook_sha256", workbook_sha256);
            }
            IxbrlCheck { relations_sha256 } => {
                push_digest_field(&mut out, true, "relations_sha256", relations_sha256);
            }
            XlsxCalculate {
                changes_sha256,
                date_system,
            } => {
                push_digest_field(&mut out, true, "changes_sha256", changes_sha256);
                push_num_field(&mut out, false, "date_system", u64::from(date_system));
            }
        }
        out.push_str("}}");
        Ok(out)
    }
}

pub(crate) fn check_quoted(value: &str) -> Result<()> {
    if value.len() > crate::frame::MAX_HEADER
        || value.contains(['"', '\\'])
        || value.chars().any(char::is_control)
    {
        return Err(Error::InvalidName);
    }
    Ok(())
}

/// A synchronous host service. Implementations own trust, deadlines and process cleanup.
pub trait CompanionHost: core::fmt::Debug + Send + Sync {
    /// Return a validated result after a clean peer exit.
    fn call(&self, request: Request<'_>) -> Result<Vec<u8>>;
}

/// Trusted parameters for one invoice scenario. Only the three closure fields
/// travel in job metadata. The configuration belongs to the launcher.
#[derive(Debug)]
pub struct InvoicePolicy {
    /// Exact bytes of the signed descriptor as a JSON object.
    pub descriptor: String,
    /// Executable authorized to evaluate this closure.
    pub engine_build: Digest32,
    /// Entry points in evaluation order.
    pub members: Vec<String>,
    /// The date of evaluation is on or after the effective date.
    pub applicable: bool,
    /// Conformance level expected in the container metadata.
    pub profile: String,
}

impl InvoicePolicy {
    #[inline(never)]
    fn parse(data: JsonRef<'_>, bytes: &[u8]) -> Result<Self> {
        object(data, 11)?;
        let profile = text(data, "profile")?;
        let syntax = text(data, "syntax")?;
        let legacy = matches!(syntax, "CiiD16B" | "UblInvoice" | "UblCreditNote");
        let (publication, effective) = match text(data, "edition")? {
            "EN16931-1.3.17" if legacy && profile == "EN 16931" => ("2026-10-12", "2026-10-12"),
            "XRechnung-3.0.2/KoSIT-2026-08-31" if legacy && profile == "XRECHNUNG" => {
                ("2026-08-31", "2026-08-31")
            }
            "Factur-X-1.10" | "ZUGFeRD-2.6"
                if syntax == "CiiD25A1"
                    && matches!(
                        profile,
                        "MINIMUM" | "BASIC WL" | "BASIC" | "EN 16931" | "EXTENDED"
                    ) =>
            {
                ("2026-12-08", "2027-01-04")
            }
            _ => return Err(Error::DescriptorMismatch),
        };
        let date = text(data, "policy_date")?;
        if text(data, "published")? != publication
            || text(data, "applies_from")? != effective
            || !crate::protocol::calendar_date(date)
        {
            return Err(Error::DescriptorMismatch);
        }
        let stages = field(data, "stages")?;
        let JsonKind::Array(n @ 2..) = stages.kind() else {
            return Err(Error::DescriptorMismatch);
        };
        let mut members = Vec::new();
        for i in 0..n {
            let stage = stages.element(i).ok_or(Error::DescriptorMismatch)?;
            object(stage, if i == 0 { 1 } else { 2 })?;
            let member = text(stage, "member")?;
            crate::records::check_name(member)?;
            if i != 0 {
                text(stage, "phase")?;
            }
            members.push(String::from(member));
        }
        let raw = bytes
            .get(data.source_range().ok_or(Error::InvalidManifest)?)
            .ok_or(Error::InvalidManifest)?;
        Ok(Self {
            descriptor: String::from(
                core::str::from_utf8(raw).map_err(|_| Error::InvalidManifest)?,
            ),
            engine_build: digest(data, "engine_build")?,
            members,
            applicable: date >= effective,
            profile: String::from(profile),
        })
    }
}
