use super::{Digest32, Error, Grant, InstalledHost, JobMeta, Operation, Peer, Request, commands};
use super::{Record, RecordLimits, records};
use crate::lists::CollectVec as _;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};
use weavon::byte_source::ByteSource;
use weavon::{Context, Diagnostic};
use weavon_companion_ipc::glyph;
use weavon_companion_ipc::protocol::FailCode;
use weavon_cos::{
    CosDoc, CosError, CosLimits, Limit, ParsePolicy, StreamDecoderGuard, StreamStageDecoder,
};

pub(crate) fn has_pdf_header(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(1024)];
    head.windows(5).enumerate().any(|(at, window)| {
        if window != b"%PDF-" {
            return false;
        }
        let mut rest = &head[at + 5..];
        let digits = |slice: &mut &[u8]| {
            let count = slice.iter().take_while(|b| b.is_ascii_digit()).count();
            *slice = &slice[count..];
            count > 0
        };
        if !digits(&mut rest) {
            return false;
        }
        let Some(after_dot) = rest.strip_prefix(b".") else {
            return false;
        };
        rest = after_dot;
        if !digits(&mut rest) {
            return false;
        }
        while let [b' ' | b'\t', tail @ ..] = rest {
            rest = tail;
        }
        matches!(rest, [] | [b'\r' | b'\n', ..])
    })
}

pub(crate) fn is_cos_pdf(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(1024)];
    if !head.windows(5).any(|window| window == b"%PDF-") {
        return false;
    }
    let limits = CosLimits {
        policy: ParsePolicy::Repair,
        ..CosLimits::default()
    };
    matches!(
        CosDoc::open(&weavon::byte_source::SliceSource(bytes), limits),
        Ok(_) | Err(CosError::Encrypted)
    )
}

fn looks_like_text_prefix(prefix: &[u8]) -> bool {
    const PREFIXES: [&str; 5] = ["```", "~~~", "# ", "## ", "### "];
    const HEADERS: [&str; 4] = ["from", "to", "subject", "date"];
    let trimmed = prefix.trim_ascii_start();
    if trimmed.is_empty() {
        return false;
    }
    let Ok(text) = std::str::from_utf8(trimmed) else {
        return false;
    };
    if text
        .bytes()
        .any(|b| b < 0x20 && !matches!(b, b'\t' | b'\r' | b'\n'))
    {
        return false;
    }
    text.lines().map(str::trim).any(|line| {
        line.is_empty()
            || PREFIXES.iter().any(|p| line.starts_with(p))
            || line.split_once(':').is_some_and(|(key, rest)| {
                !rest.is_empty() && HEADERS.iter().any(|h| key.eq_ignore_ascii_case(h))
            })
    })
}

pub(crate) fn sniffs_as_pdf(name: &str, bytes: &[u8]) -> bool {
    if weavon::formats::native_extension_format(name).is_some()
        || !bytes.trim_ascii_end().ends_with(b"%%EOF")
    {
        return false;
    }
    let head = &bytes[..bytes.len().min(1024)];
    let Some(header_at) = head.windows(5).position(|window| window == b"%PDF-") else {
        return false;
    };
    !looks_like_text_prefix(&head[..header_at]) && is_cos_pdf(bytes)
}

pub(crate) fn sniff_input_format(name: &str, bytes: &[u8]) -> crate::Result<String> {
    if weavon::sniff_format(bytes).confidence == weavon::SniffConfidence::Fallback
        && sniffs_as_pdf(name, bytes)
    {
        return Ok(weavon::FormatId::Pdf.as_str().to_owned());
    }
    Ok(weavon::formats::native_input_format(name, bytes)?.to_owned())
}

pub(crate) fn is_pdf_bytes(bytes: &[u8]) -> bool {
    has_pdf_header(bytes) || is_cos_pdf(bytes)
}

pub(crate) fn hex_str(digest: Digest32, buf: &mut [u8; 64]) -> &str {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for (i, &b) in digest.as_bytes().iter().enumerate() {
        buf[2 * i] = HEX[(b >> 4) as usize];
        buf[2 * i + 1] = HEX[(b & 0x0f) as usize];
    }
    std::str::from_utf8(buf).unwrap_or_default()
}

pub(crate) fn digest(bytes: &[u8]) -> Digest32 {
    Digest32::from_bytes(*weavon::revision::Sha256Digest::of(bytes).as_bytes())
}

pub(crate) fn grant(op: Operation) -> Grant {
    Grant {
        bytes: 512 << 20,
        steps: 1 << 30,
        max_out: op.limits().1,
        ms: 30_000,
        depth: 64,
    }
}

pub(crate) struct Stages {
    host: Option<InstalledHost>,
    decoded: RefCell<Vec<(Digest32, Vec<u8>)>>,
    invalid: RefCell<Vec<Digest32>>,
    remaining: Cell<usize>,
    fuel: Cell<u64>,
    deadline: Instant,
    refused: Cell<bool>,
}

struct StagesGuard {
    stages: Rc<Stages>,
    _decoder: StreamDecoderGuard,
}

impl Stages {
    #[inline(never)]
    fn enter(sandbox: bool) -> StagesGuard {
        let grant = grant(Operation::PdfBrotli);
        let stages = Rc::new(Self {
            host: if sandbox {
                None
            } else {
                commands::host(Peer::Press).ok()
            },
            decoded: RefCell::default(),
            invalid: RefCell::default(),
            remaining: Cell::new(64 << 20),
            fuel: Cell::new(grant.steps),
            deadline: Instant::now() + Duration::from_millis(grant.ms),
            refused: Cell::new(false),
        });
        let decoder = weavon_cos::enter_stream_decoder(stages.clone());
        StagesGuard {
            stages,
            _decoder: decoder,
        }
    }

    pub(crate) fn scope<T>(sandbox: bool, run: impl FnOnce(&Self) -> T) -> T {
        let guard = Self::enter(sandbox);
        run(&guard.stages)
    }

    pub(crate) fn inspect(&self, source: &dyn ByteSource) -> Vec<String> {
        let mut issues = Vec::new();
        let limits = CosLimits {
            policy: ParsePolicy::Repair,
            deadline: Some(self.deadline),
            ..CosLimits::default()
        };
        let result = CosDoc::open(source, limits).and_then(|doc| {
            doc.inspect_brotli(|object, index, cause| {
                issues.push(format!(
                    "Object {object}, filter {index} /BrotliDecode: {cause}."
                ));
            })
        });
        if let Err(error) = result
            && (self.refused.get()
                || matches!(error, CosError::Timeout | CosError::Limit(_))
                || !self.decoded.borrow().is_empty())
        {
            issues.push(format!("/BrotliDecode: {error}."));
        }
        issues
    }

    #[inline(never)]
    fn check_stages(&self, source: &dyn ByteSource, fail_on_issues: bool) -> crate::Result<()> {
        let issues = self.inspect(source);
        if self.refused.get() {
            return Err(commands::missing(
                Peer::Press,
                &weavon_data::concat2(&issues.join(" "), " "),
            ));
        }
        if fail_on_issues && !issues.is_empty() {
            return Err(crate::app_err(&issues.join(" ")));
        }
        Ok(())
    }

    pub(crate) fn require(&self, source: &dyn ByteSource) -> crate::Result<()> {
        self.check_stages(source, true)
    }

    pub(crate) fn require_press(&self, source: &dyn ByteSource) -> crate::Result<()> {
        self.check_stages(source, false)
    }

    #[inline(never)]
    pub(crate) fn require_pdf(&self, bytes: &[u8]) -> crate::Result<bool> {
        let pdf = is_pdf_bytes(bytes);
        if pdf {
            self.require(&weavon::byte_source::SliceSource(bytes))?;
        }
        Ok(pdf)
    }

    #[inline(never)]
    fn prepare_read(
        &self,
        strict: bool,
        source: &dyn ByteSource,
        context: &mut Context,
    ) -> crate::Result<()> {
        if strict {
            self.require(source)?;
        } else {
            for issue in self.inspect(source) {
                context.emit_diagnostic(Diagnostic::warning("W_PDF_STREAM_SKIPPED", issue));
            }
        }
        Ok(())
    }

    pub(crate) fn read<T>(
        settings: &crate::settings::Settings,
        source: &dyn ByteSource,
        context: &mut Context,
        read: impl FnOnce(&mut Context) -> weavon::Result<T>,
    ) -> crate::Result<T> {
        let guard = Self::enter(settings.sandbox);
        guard
            .stages
            .prepare_read(settings.native.strict, source, context)?;
        let result = read(context);
        if settings.native.strict && guard.stages.refused.get() {
            return Err(commands::missing(Peer::Press, "/BrotliDecode. "));
        }
        Ok(result?)
    }

    pub(crate) fn proof_pins(&self) -> crate::Result<(Digest32, Digest32)> {
        self.host
            .as_ref()
            .and_then(|host| host.verified(Peer::Proof).ok())
            .and_then(|checked| {
                checked.session().ok()?;
                checked.signed.glyphs
            })
            .ok_or_else(|| commands::missing(Peer::Proof, ""))
    }

    pub(crate) fn glyphs(
        &self,
        pdf: &[u8],
        pins: (Digest32, Digest32),
    ) -> super::Result<(glyph::Evidence, String)> {
        let host = self.host.as_ref().ok_or(Error::UnverifiedPeer)?;
        let mut grant = grant(Operation::PdfGlyphs);
        grant.ms = super::time_left(self.deadline)?.as_millis().max(1) as u64;
        let decoded = self.decoded.borrow();
        let entries = decoded
            .iter()
            .map(|(key, bytes)| Record { key: *key, bytes })
            .collect_vec();
        let max = records::MAX_PDF_BODY.min(grant.bytes);
        let limits = RecordLimits {
            max_suffix: max as usize,
            max_record: max as usize,
        };
        let mut fuel = super::budget(grant);
        let body = records::encode_records(pdf, &entries, limits, max, &mut fuel)?;
        let meta = JobMeta::PdfGlyphs {
            policy_sha256: pins.0,
            references_sha256: pins.1,
            transcript_bytes: (body.len() - pdf.len()) as u64,
        };
        let response = host.run(
            Request {
                meta,
                body: &body,
                grant,
            },
            self.deadline,
        )?;
        let evidence = glyph::verify(&response, pdf, pins, &mut fuel)?;
        Ok((
            evidence,
            String::from_utf8(response).map_err(|_| Error::InvalidMessage)?,
        ))
    }

    pub(crate) fn refused(&self) -> bool {
        self.refused.get()
    }

    fn decode(&self, coded: &[u8], cap: usize) -> super::Result<Vec<u8>> {
        if self.refused.get() {
            return Err(Error::UnverifiedPeer);
        }
        let fuel = self.fuel.get();
        let mut grant = grant(Operation::PdfBrotli);
        grant.max_out = cap.min(self.remaining.get()) as u64;
        grant.steps = (coded.len() as u64)
            .saturating_add(grant.max_out)
            .saturating_mul(8)
            .saturating_add(1 << 20)
            .min(fuel);
        grant.ms = super::time_left(self.deadline)?.as_millis().max(1) as u64;
        if grant.max_out == 0 || grant.steps == 0 {
            return Err(Error::DecodedLimit);
        }
        let key = digest(coded);
        if let Ok(i) = self
            .decoded
            .borrow()
            .binary_search_by_key(&key, |(k, _)| *k)
        {
            let decoded = self.decoded.borrow();
            let bytes = &decoded[i].1;
            if bytes.len() as u64 > grant.max_out {
                return Err(Error::DecodedLimit);
            }
            return Ok(bytes.clone());
        }
        if self.invalid.borrow().binary_search(&key).is_ok() {
            return Err(Error::PeerFailed(FailCode::Invalid));
        }
        let host = self.host.as_ref().ok_or(Error::UnverifiedPeer)?;
        let reply = host
            .run_metered(
                Request {
                    meta: JobMeta::PdfBrotli,
                    body: coded,
                    grant,
                },
                self.deadline,
            )
            .inspect_err(|error| {
                if matches!(error, Error::PeerFailed(FailCode::Invalid)) {
                    let mut invalid = self.invalid.borrow_mut();
                    if let Err(i) = invalid.binary_search(&key) {
                        invalid.insert(i, key);
                    }
                }
                if matches!(error, Error::PeerFailed(_) | Error::GrantExceeded) {
                    self.fuel.set(fuel.saturating_sub(grant.steps));
                }
            })?;
        self.fuel.set(fuel.saturating_sub(reply.steps));
        let mut decoded = self.decoded.borrow_mut();
        if let Err(i) = decoded.binary_search_by_key(&key, |(k, _)| *k) {
            decoded.insert(i, (key, reply.bytes.clone()));
        }
        Ok(reply.bytes)
    }
}

impl StreamStageDecoder for Stages {
    fn brotli(&self, coded: &[u8], cap: usize) -> Result<Vec<u8>, CosError> {
        let exhausted = || CosError::Limit(Limit::TotalDecodedLen);
        self.fuel.set(
            self.fuel
                .get()
                .checked_sub(coded.len() as u64 + 1)
                .ok_or_else(exhausted)?,
        );
        let decoded = self.decode(coded, cap).map_err(|error| match error {
            Error::PeerFailed(FailCode::Invalid) => CosError::Malformed {
                offset: 0,
                reason: "invalid Brotli data",
            },
            Error::Deadline => CosError::Timeout,
            Error::BodyLimit
            | Error::GrantExceeded
            | Error::DecodedLimit
            | Error::PeerFailed(FailCode::Limit) => exhausted(),
            _ => {
                self.refused.set(true);
                CosError::UnsupportedFilter("BrotliDecode".into())
            }
        })?;
        self.fuel.set(
            self.fuel
                .get()
                .checked_sub(decoded.len() as u64)
                .ok_or_else(exhausted)?,
        );
        self.remaining.set(
            self.remaining
                .get()
                .checked_sub(decoded.len())
                .ok_or_else(exhausted)?,
        );
        Ok(decoded)
    }
}
