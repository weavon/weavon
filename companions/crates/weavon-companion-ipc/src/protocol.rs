//! Host-side validation for one authenticated companion connection.

use crate::{
    Error, Frame, Result,
    records::{InvoiceMeta, MAX_PDF_BODY, MAX_XML, check_name},
};
use weavon_base::{
    hash::Digest32,
    json::{JsonKind, JsonRef},
};

pub const PROTOCOL: &str = "companion-ipc-v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Peer {
    Press,
    Proof,
}

impl Peer {
    pub fn name(self) -> &'static str {
        match self {
            Self::Press => "press",
            Self::Proof => "proof",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    PdfBrotli,
    PdfGlyphs,
    InvoiceXml,
}

impl Operation {
    pub fn name(self) -> &'static str {
        match self {
            Self::PdfBrotli => "pdf.brotli",
            Self::PdfGlyphs => "pdf.glyphs",
            Self::InvoiceXml => "invoice.xml",
        }
    }

    fn owner(self) -> Peer {
        match self {
            Self::PdfGlyphs => Peer::Proof,
            Self::PdfBrotli | Self::InvoiceXml => Peer::Press,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Identity<'a> {
    pub peer: Peer,
    pub version: &'a str,
    pub generation: u64,
    pub executable_sha256: Digest32,
}

/// The host obtains these values from the installed executable and its trust
/// checks. No message from the child can supply them.
#[derive(Debug, Clone, Copy)]
pub struct Installation<'a> {
    pub actual: Identity<'a>,
    pub signature_valid: bool,
    pub revoked: bool,
    pub host_version_supported: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sender {
    Host,
    Companion,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grant {
    pub max_out: u64,
    pub bytes: u64,
    pub steps: u64,
    pub depth: u16,
    pub ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobMeta<'a> {
    PdfBrotli,
    PdfGlyphs {
        policy_sha256: Digest32,
        references_sha256: Digest32,
        transcript_bytes: u64,
    },
    InvoiceXml(InvoiceMeta<'a>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailCode {
    Invalid,
    Unsupported,
    Limit,
    Cancelled,
    Internal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Message<'a> {
    Hello,
    Ready,
    Job {
        id: u32,
        grant: Grant,
        meta: JobMeta<'a>,
    },
    Done {
        id: u32,
        bytes_used: u64,
        steps_used: u64,
    },
    Fail {
        id: u32,
        code: FailCode,
        debit: Grant,
    },
}

#[derive(Debug, Clone, Copy)]
enum State {
    Hello,
    Ready,
    Idle(u32),
    Running(u32, Grant),
    Finished,
    Rejected,
}

#[derive(Debug)]
pub struct Session<'a> {
    signed: Identity<'a>,
    core: &'a str,
    ops: &'a [Operation],
    state: State,
}

fn object(value: JsonRef<'_>, fields: usize) -> Result<()> {
    if value.kind() == JsonKind::Object(fields) {
        Ok(())
    } else {
        Err(Error::InvalidMessage)
    }
}

fn field<'a>(value: JsonRef<'a>, name: &str) -> Result<JsonRef<'a>> {
    value.get(name).ok_or(Error::InvalidMessage)
}

fn text<'a>(value: JsonRef<'a>, name: &str) -> Result<&'a str> {
    match field(value, name)?.kind() {
        JsonKind::String(s) if !s.is_empty() => Ok(s),
        _ => Err(Error::InvalidMessage),
    }
}

fn number(value: JsonRef<'_>, name: &str) -> Result<u64> {
    match field(value, name)?.kind() {
        JsonKind::Number(s) => s.parse().map_err(|_| Error::InvalidMessage),
        _ => Err(Error::InvalidMessage),
    }
}

fn digest(value: JsonRef<'_>, name: &str) -> Result<Digest32> {
    Digest32::from_hex(text(value, name)?).map_err(|_| Error::InvalidMessage)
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

fn parse_job(header: JsonRef<'_>, op: Operation, body: u64) -> Result<(Grant, JobMeta<'_>)> {
    let positive = |name| {
        let value = number(header, name)?;
        if value == 0 {
            Err(Error::InvalidGrant)
        } else {
            Ok(value)
        }
    };
    let grant = Grant {
        max_out: positive("max_out")?,
        bytes: positive("bytes")?,
        steps: positive("steps")?,
        depth: u16::try_from(positive("depth")?).map_err(|_| Error::InvalidGrant)?,
        ms: positive("ms")?,
    };
    let meta = field(header, "meta")?;
    let parsed = match op {
        Operation::PdfBrotli => {
            object(meta, 0)?;
            if body > 16 * 1024 * 1024 {
                return Err(Error::BodyLimit);
            }
            JobMeta::PdfBrotli
        }
        Operation::PdfGlyphs => {
            object(meta, 3)?;
            let transcript_bytes = number(meta, "transcript_bytes")?;
            if body > MAX_PDF_BODY || transcript_bytes > body {
                return Err(Error::BodyLimit);
            }
            if grant.max_out > 32 * 1024 * 1024 {
                return Err(Error::InvalidGrant);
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
            if grant.max_out > 8 * 1024 * 1024 {
                return Err(Error::InvalidGrant);
            }
            let scenario = text(meta, "scenario")?;
            check_name(scenario)?;
            JobMeta::InvoiceXml(InvoiceMeta {
                scenario,
                closure_sha256: digest(meta, "closure_sha256")?,
                closure_bytes,
            })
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

    /// Apply this limit before decoding a frame from this sender.
    pub fn body_grant(&self, sender: Sender, host_grant: u64) -> u64 {
        match (self.state, sender) {
            (State::Idle(_), Sender::Host) => host_grant,
            (State::Running(_, grant), Sender::Companion) => grant.max_out.min(host_grant),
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
        let state = core::mem::replace(&mut self.state, State::Rejected);
        let header = frame.json();
        let body = frame.body().len() as u64;
        let kind = text(header, "t")?;
        let (next, message) = match (kind, sender, state) {
            ("hello", Sender::Host, State::Hello) => {
                handshake(header, body, 3)?;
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
                let advertised = field(header, "ops")?;
                if advertised.kind() != JsonKind::Array(self.ops.len()) {
                    return Err(Error::UnsupportedOperation);
                }
                for op in self.ops {
                    if !(0..self.ops.len()).any(|i| {
                        advertised
                            .element(i)
                            .is_some_and(|v| v.kind() == JsonKind::String(op.name()))
                    }) {
                        return Err(Error::UnsupportedOperation);
                    }
                }
                (State::Idle(1), Message::Ready)
            }
            ("job", Sender::Companion, _) | ("job", _, State::Running(..)) => {
                return Err(Error::NestedCall);
            }
            ("job", Sender::Host, State::Idle(id)) => {
                object(header, 9)?;
                check_id(header, id)?;
                let name = text(header, "op")?;
                let op = self
                    .ops
                    .iter()
                    .copied()
                    .find(|op| op.name() == name)
                    .ok_or(Error::UnsupportedOperation)?;
                let (grant, meta) = parse_job(header, op, body)?;
                (State::Running(id, grant), Message::Job { id, grant, meta })
            }
            ("done", Sender::Companion, State::Running(id, grant)) => {
                object(header, 4)?;
                check_id(header, id)?;
                let bytes_used = number(header, "bytes_used")?;
                let steps_used = number(header, "steps_used")?;
                if body > grant.max_out || bytes_used > grant.bytes || steps_used > grant.steps {
                    return Err(Error::GrantExceeded);
                }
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
            ("fail", Sender::Companion, State::Running(id, grant)) => {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum Exit {
    Clean = 0,
    Finding = 1,
    Incomplete = 2,
    RequiredCompanion = 4,
}

impl Exit {
    pub fn combine(self, other: Self) -> Self {
        self.max(other)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Diagnostic {
    pub code: &'static str,
    pub guidance: Option<&'static str>,
    pub fix: Option<&'static str>,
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
