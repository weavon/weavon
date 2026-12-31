//! Host-side validation for one authenticated companion connection.

use crate::{
    Error, Frame, Result,
    records::{InvoiceMeta, MAX_XML, check_name},
};
use alloc::string::String;
use weavon_base::{
    hash::{Digest32, Sha256},
    json::{JsonKind, JsonRef},
};

/// Version of the session protocol.
pub const PROTOCOL: &str = "companion-ipc-v1";

/// A signed native companion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Peer {
    /// The document processing companion.
    Press,
    /// The evidence companion.
    Proof,
}

impl Peer {
    /// The name in the signed descriptor.
    pub fn name(self) -> &'static str {
        match self {
            Self::Press => "press",
            Self::Proof => "proof",
        }
    }
}

pub use crate::schema::Operation;

/// Identity of a companion in an installed generation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Identity<'a> {
    /// Companion that owns the operations.
    pub peer: Peer,
    /// Companion release.
    pub version: &'a str,
    /// Sequence of the signed index.
    pub generation: u64,
    /// Digest of the program bytes.
    pub executable_sha256: Digest32,
}

/// The host obtains these values from the installed executable and its trust
/// checks. No message from the child can supply them.
#[derive(Debug, Clone, Copy)]
pub struct Installation<'a> {
    /// Identity observed at launch.
    pub actual: Identity<'a>,
    /// The signature chain reaches a trusted root.
    pub signature_valid: bool,
    /// The index has revoked the pack or signing key.
    pub revoked: bool,
    /// The host is in the signed release range.
    pub host_version_supported: bool,
}

/// The endpoint that wrote a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sender {
    /// The process that grants resources.
    Host,
    /// The installed program.
    Companion,
}

/// Limits for one job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grant {
    /// Maximum result length in bytes.
    pub max_out: u64,
    /// Memory budget in bytes.
    pub bytes: u64,
    /// Work budget.
    pub steps: u64,
    /// Maximum nesting depth.
    pub depth: u16,
    /// Deadline in milliseconds.
    pub ms: u64,
}

/// Parameters that accompany the raw input of a job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobMeta<'a> {
    /// A coded stream stage.
    PdfBrotli,
    /// A PDF and its host-generated stage records.
    PdfGlyphs {
        /// Digest of the comparison policy.
        policy_sha256: Digest32,
        /// Digest of the reference set.
        references_sha256: Digest32,
        /// Size of the stage suffix including headers.
        transcript_bytes: u64,
    },
    /// A document and its verified in-memory rule set.
    InvoiceXml(InvoiceMeta<'a>),
    /// A baseline and ordered amendments.
    CurrentConsolidate {
        /// Effective date in ISO calendar form.
        as_of: &'a str,
    },
    /// The selected chart panel.
    ChartExtract {
        /// Zero-based panel number.
        panel: u32,
    },
    /// A report bound to a workbook revision and a period.
    ReportRollover {
        /// Target reporting period.
        period: &'a str,
        /// Workbook revision.
        workbook_sha256: Digest32,
    },
    /// A filing and its declared relationships.
    IxbrlCheck {
        /// Digest of the declared calculation relationships.
        relations_sha256: Digest32,
    },
    /// A workbook and the changed cells.
    XlsxCalculate {
        /// Digest of the edits to recalculate.
        changes_sha256: Digest32,
        /// Excel date system, 1900 or 1904.
        date_system: u16,
    },
}

impl JobMeta<'_> {
    /// The wire operation selected by these parameters.
    pub const fn operation(self) -> Operation {
        match self {
            Self::PdfBrotli => Operation::PdfBrotli,
            Self::PdfGlyphs { .. } => Operation::PdfGlyphs,
            Self::InvoiceXml(_) => Operation::InvoiceXml,
            Self::CurrentConsolidate { .. } => Operation::CurrentConsolidate,
            Self::ChartExtract { .. } => Operation::ChartExtract,
            Self::ReportRollover { .. } => Operation::ReportRollover,
            Self::IxbrlCheck { .. } => Operation::IxbrlCheck,
            Self::XlsxCalculate { .. } => Operation::XlsxCalculate,
        }
    }
}

/// A refusal reported by a companion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailCode {
    /// The input is invalid.
    Invalid,
    /// The requested operation is unavailable.
    Unsupported,
    /// The operation exhausted its budget.
    Limit,
    /// The job was cancelled.
    Cancelled,
    /// The peer could not finish the job.
    Internal,
}

/// A message accepted by a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Message<'a> {
    /// The host offered the protocol.
    Hello,
    /// The peer confirmed its identity and operations.
    Ready,
    /// A request with its own budget.
    Job {
        /// Monotonic job number.
        id: u32,
        /// Limits for this job.
        grant: Grant,
        /// Operation parameters.
        meta: JobMeta<'a>,
    },
    /// A successful response with measured usage.
    Done {
        /// Monotonic job number.
        id: u32,
        /// Bytes charged by the peer.
        bytes_used: u64,
        /// Steps charged by the peer.
        steps_used: u64,
    },
    /// A refusal charged at the full grant.
    Fail {
        /// Monotonic job number.
        id: u32,
        /// Machine-readable reason.
        code: FailCode,
        /// Budget charged for a refused job.
        debit: Grant,
    },
}

#[derive(Debug, Clone, Copy)]
enum State {
    Hello,
    Ready,
    Idle(u32),
    Running(u32, Grant, Operation, Digest32),
    Finished,
    Rejected,
}

/// Validation state for one authenticated connection.
#[derive(Debug)]
pub struct Session<'a> {
    signed: Identity<'a>,
    core: &'a str,
    ops: &'a [Operation],
    state: State,
}

#[inline(never)]
pub(crate) fn object(value: JsonRef<'_>, fields: usize) -> Result<()> {
    if value.kind() == JsonKind::Object(fields) {
        Ok(())
    } else {
        Err(Error::InvalidMessage)
    }
}

#[inline(never)]
pub(crate) fn field<'a>(value: JsonRef<'a>, name: &str) -> Result<JsonRef<'a>> {
    value.get(name).ok_or(Error::InvalidMessage)
}

#[inline(never)]
pub(crate) fn text<'a>(value: JsonRef<'a>, name: &str) -> Result<&'a str> {
    match field(value, name)?.kind() {
        JsonKind::String(s) if !s.is_empty() => Ok(s),
        _ => Err(Error::InvalidMessage),
    }
}

#[inline(never)]
pub(crate) fn number(value: JsonRef<'_>, name: &str) -> Result<u64> {
    match field(value, name)?.kind() {
        JsonKind::Number(s) => s.parse().map_err(|_| Error::InvalidMessage),
        _ => Err(Error::InvalidMessage),
    }
}

#[inline(never)]
pub(crate) fn digest(value: JsonRef<'_>, name: &str) -> Result<Digest32> {
    Digest32::from_hex(text(value, name)?).map_err(|_| Error::InvalidMessage)
}

#[inline(never)]
pub(crate) fn check_texts(value: JsonRef<'_>, pairs: &[(&str, &str)]) -> Result<()> {
    for &(name, expected) in pairs {
        if text(value, name)? != expected {
            return Err(Error::InvalidMessage);
        }
    }
    Ok(())
}

#[inline(never)]
pub(crate) fn push_hex(out: &mut String, digest: Digest32) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut buf = [0u8; 64];
    for (i, &b) in digest.as_bytes().iter().enumerate() {
        buf[2 * i] = HEX[(b >> 4) as usize];
        buf[2 * i + 1] = HEX[(b & 0x0f) as usize];
    }
    out.push_str(core::str::from_utf8(&buf).unwrap_or_default());
}

#[inline(never)]
pub(crate) fn push_u64(out: &mut String, mut value: u64) {
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    out.push_str(core::str::from_utf8(&buf[i..]).unwrap_or_default());
}

fn check_id(header: JsonRef<'_>, expected: u32) -> Result<()> {
    if number(header, "id")? != u64::from(expected) {
        return Err(Error::InvalidId);
    }
    Ok(())
}

fn handshake(header: JsonRef<'_>, body: u64, fields: usize) -> Result<()> {
    object(header, fields)?;
    if body != 0 {
        return Err(Error::InvalidMessage);
    }
    if text(header, "protocol")? != PROTOCOL {
        return Err(Error::VersionMismatch);
    }
    Ok(())
}

pub(crate) fn calendar_date(date: &str) -> bool {
    let [a, b, c, d, b'-', e, f, b'-', g, h] = date.as_bytes() else {
        return false;
    };
    if ![a, b, c, d, e, f, g, h].into_iter().all(u8::is_ascii_digit) {
        return false;
    }
    let pair = |x: &u8, y: &u8| (x - b'0') * 10 + (y - b'0');
    let year = u16::from(pair(a, b)) * 100 + u16::from(pair(c, d));
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let days = match pair(e, f) {
        2 => 28 + u8::from(leap),
        4 | 6 | 9 | 11 => 30,
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        _ => return false,
    };
    year != 0 && (1..=days).contains(&pair(g, h))
}

#[inline(never)]
fn positive(header: JsonRef<'_>, name: &str) -> Result<u64> {
    let value = number(header, name)?;
    if value == 0 {
        Err(Error::InvalidGrant)
    } else {
        Ok(value)
    }
}

#[inline(never)]
fn parse_job(header: JsonRef<'_>, op: Operation, body: u64) -> Result<(Grant, JobMeta<'_>)> {
    let grant = Grant {
        max_out: positive(header, "max_out")?,
        bytes: positive(header, "bytes")?,
        steps: positive(header, "steps")?,
        depth: u16::try_from(positive(header, "depth")?).map_err(|_| Error::InvalidGrant)?,
        ms: positive(header, "ms")?,
    };
    if number(header, "schema")? != op.schema() {
        return Err(Error::VersionMismatch);
    }
    let (max_in, max_out) = op.limits();
    if body > max_in.min(grant.bytes) {
        return Err(Error::BodyLimit);
    }
    if grant.max_out > max_out {
        return Err(Error::InvalidGrant);
    }
    let meta = field(header, "meta")?;
    let parsed = match op {
        Operation::PdfBrotli => {
            object(meta, 0)?;
            JobMeta::PdfBrotli
        }
        Operation::PdfGlyphs => {
            object(meta, 3)?;
            let transcript_bytes = number(meta, "transcript_bytes")?;
            if transcript_bytes > body {
                return Err(Error::BodyLimit);
            }
            JobMeta::PdfGlyphs {
                policy_sha256: digest(meta, "policy_sha256")?,
                references_sha256: digest(meta, "references_sha256")?,
                transcript_bytes,
            }
        }
        Operation::InvoiceXml => {
            object(meta, 3)?;
            let closure_bytes = number(meta, "closure_bytes")?;
            if closure_bytes == 0
                || body
                    .checked_sub(closure_bytes)
                    .is_none_or(|xml| xml > MAX_XML)
            {
                return Err(Error::BodyLimit);
            }
            let scenario = text(meta, "scenario")?;
            check_name(scenario)?;
            JobMeta::InvoiceXml(InvoiceMeta {
                scenario,
                closure_sha256: digest(meta, "closure_sha256")?,
                closure_bytes,
            })
        }
        Operation::CurrentConsolidate => {
            object(meta, 1)?;
            let as_of = text(meta, "as_of")?;
            if !calendar_date(as_of) {
                return Err(Error::InvalidMessage);
            }
            JobMeta::CurrentConsolidate { as_of }
        }
        Operation::ChartExtract => {
            object(meta, 1)?;
            let panel = number(meta, "panel")?
                .try_into()
                .map_err(|_| Error::InvalidMessage)?;
            JobMeta::ChartExtract { panel }
        }
        Operation::ReportRollover => {
            object(meta, 2)?;
            let period = text(meta, "period")?;
            check_name(period)?;
            JobMeta::ReportRollover {
                period,
                workbook_sha256: digest(meta, "workbook_sha256")?,
            }
        }
        Operation::IxbrlCheck => {
            object(meta, 1)?;
            JobMeta::IxbrlCheck {
                relations_sha256: digest(meta, "relations_sha256")?,
            }
        }
        Operation::XlsxCalculate => {
            object(meta, 2)?;
            let date_system = match number(meta, "date_system")? {
                date @ (1900 | 1904) => date as u16,
                _ => return Err(Error::InvalidMessage),
            };
            JobMeta::XlsxCalculate {
                changes_sha256: digest(meta, "changes_sha256")?,
                date_system,
            }
        }
    };
    Ok((grant, parsed))
}

impl<'a> Session<'a> {
    /// Supply identity and operations from the signed manifest, separately
    /// from the host's observations of the installed peer.
    pub fn new(
        core: &'a str,
        signed: Identity<'a>,
        ops: &'a [Operation],
        installed: Installation<'_>,
    ) -> Result<Self> {
        if !installed.signature_valid
            || installed.revoked
            || installed.actual != signed
            || signed.version.is_empty()
        {
            return Err(Error::UnverifiedPeer);
        }
        if !installed.host_version_supported || core.is_empty() {
            return Err(Error::VersionMismatch);
        }
        crate::schema::check_quoted(core)?;
        if ops.is_empty()
            || ops
                .iter()
                .enumerate()
                .any(|(i, op)| op.owner() != signed.peer || ops[..i].contains(op))
        {
            return Err(Error::UnsupportedOperation);
        }
        Ok(Self {
            core,
            signed,
            ops,
            state: State::Hello,
        })
    }

    /// Offer only operations from the signed descriptor.
    pub fn hello(&self) -> String {
        let mut out = String::from(r#"{"t":"hello","protocol":""#);
        out.push_str(PROTOCOL);
        out.push_str(r#"","core":""#);
        out.push_str(self.core);
        out.push_str(r#"","ops":{"#);
        for (i, op) in self.ops.iter().enumerate() {
            if i != 0 {
                out.push(',');
            }
            out.push('"');
            out.push_str(op.name());
            out.push_str(r#"":"#);
            push_u64(&mut out, op.schema());
        }
        out.push_str("}}");
        out
    }

    /// Apply this limit before decoding a frame from this sender.
    pub fn body_grant(&self, sender: Sender, host_grant: u64) -> u64 {
        match (self.state, sender) {
            (State::Idle(_), Sender::Host) => host_grant,
            (State::Running(_, grant, ..), Sender::Companion) => grant.max_out.min(host_grant),
            _ => 0,
        }
    }

    /// Validate a host frame before sending it, or a peer frame on receipt.
    /// A rejected message closes the connection.
    pub fn accept<'f, B: AsRef<[u8]>>(
        &mut self,
        sender: Sender,
        frame: &'f Frame<B>,
    ) -> Result<Message<'f>> {
        self.accept_inner(sender, frame.json(), frame.body())
    }

    #[inline(never)]
    fn accept_inner<'f>(
        &mut self,
        sender: Sender,
        header: JsonRef<'f>,
        raw_body: &'f [u8],
    ) -> Result<Message<'f>> {
        let state = core::mem::replace(&mut self.state, State::Rejected);
        let body = raw_body.len() as u64;
        let kind = text(header, "t")?;
        let (next, message) = match (kind, sender, state) {
            ("hello", Sender::Host, State::Hello) => {
                handshake(header, body, 4)?;
                crate::schema::check_ops(header, self.ops)?;
                if text(header, "core")? != self.core {
                    return Err(Error::VersionMismatch);
                }
                (State::Ready, Message::Hello)
            }
            ("ready", Sender::Companion, State::Ready) => {
                handshake(header, body, 5)?;
                if text(header, "name")? != self.signed.peer.name()
                    || text(header, "version")? != self.signed.version
                {
                    return Err(Error::UnverifiedPeer);
                }
                crate::schema::check_ops(header, self.ops)?;
                (State::Idle(1), Message::Ready)
            }
            ("job", Sender::Companion, _) | ("job", _, State::Running(..)) => {
                return Err(Error::NestedCall);
            }
            ("job", Sender::Host, State::Idle(id)) => {
                object(header, 10)?;
                check_id(header, id)?;
                let name = text(header, "op")?;
                let op = self
                    .ops
                    .iter()
                    .copied()
                    .find(|op| op.name() == name)
                    .ok_or(Error::UnsupportedOperation)?;
                let (grant, meta) = parse_job(header, op, body)?;
                (
                    State::Running(id, grant, op, Sha256::digest(raw_body)),
                    Message::Job { id, grant, meta },
                )
            }
            ("done", Sender::Companion, State::Running(id, grant, op, input)) => {
                object(header, 4)?;
                check_id(header, id)?;
                let bytes_used = number(header, "bytes_used")?;
                let steps_used = number(header, "steps_used")?;
                if body > grant.max_out || bytes_used > grant.bytes || steps_used > grant.steps {
                    return Err(Error::GrantExceeded);
                }
                op.check_result(raw_body, input, grant)?;
                let next = id.checked_add(1).map_or(State::Finished, State::Idle);
                (
                    next,
                    Message::Done {
                        id,
                        bytes_used,
                        steps_used,
                    },
                )
            }
            ("fail", Sender::Companion, State::Running(id, grant, ..)) => {
                object(header, 3)?;
                check_id(header, id)?;
                if body != 0 {
                    return Err(Error::InvalidMessage);
                }
                let code = match text(header, "code")? {
                    "invalid" => FailCode::Invalid,
                    "unsupported" => FailCode::Unsupported,
                    "limit" => FailCode::Limit,
                    "cancelled" => FailCode::Cancelled,
                    "internal" => FailCode::Internal,
                    _ => return Err(Error::InvalidMessage),
                };
                (
                    State::Finished,
                    Message::Fail {
                        id,
                        code,
                        debit: grant,
                    },
                )
            }
            ("hello" | "ready" | "job" | "done" | "fail", ..) => {
                return Err(Error::UnexpectedMessage);
            }
            _ => return Err(Error::UnknownKind),
        };
        self.state = next;
        Ok(message)
    }

    /// Call at EOF. The host owns child termination and the exit status.
    pub fn finish(self, clean_exit: bool) -> Result<()> {
        if clean_exit && matches!(self.state, State::Idle(_) | State::Finished) {
            Ok(())
        } else {
            Err(Error::UncleanExit)
        }
    }
}

/// Exit status ordered by precedence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum Exit {
    /// All checks passed.
    Clean = 0,
    /// The checks found a problem.
    Finding = 1,
    /// A check could not finish.
    Incomplete = 2,
    /// A required companion is missing or refused.
    RequiredCompanion = 4,
}

impl Exit {
    /// Return the higher-priority status.
    pub fn combine(self, other: Self) -> Self {
        self.max(other)
    }
}

/// Guidance for an unavailable companion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Diagnostic {
    /// Machine-readable reason.
    pub code: &'static str,
    /// A diagnostic command when trust is missing.
    pub guidance: Option<&'static str>,
    /// An install command when the root is valid.
    pub fix: Option<&'static str>,
    /// Status for this refusal.
    pub exit: Exit,
}

/// Pass the result of trusted root validation. Both absent and malformed
/// configurations must supply false.
pub fn missing_companion(peer: Peer, has_valid_trusted_root: bool) -> Diagnostic {
    if has_valid_trusted_root {
        Diagnostic {
            code: "E_COMPANION_MISSING",
            guidance: None,
            fix: Some(match peer {
                Peer::Press => "Fix: weavon pack install press",
                Peer::Proof => "Fix: weavon pack install proof",
            }),
            exit: Exit::RequiredCompanion,
        }
    } else {
        Diagnostic {
            code: "E_PACK_ROOT_MISSING",
            guidance: Some("weavon doctor pack"),
            fix: None,
            exit: Exit::RequiredCompanion,
        }
    }
}
