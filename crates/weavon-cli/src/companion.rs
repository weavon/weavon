//! Local, single-job processes from the signed pack store.

mod commands;
pub(crate) mod pdf;
pub(crate) use commands::{host, missing, pack_command};

use crate::pack_loader::{self, ocr};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
#[cfg(not(unix))]
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};
use weavon::WEAVON_VERSION;
use weavon::byte_source::ByteSource;
use weavon::pack::{
    FsPackStore, PackError, PackLimits, PackName, PackStore as _, RootKeyRing, SIGNATURE_LEN,
    StageOutcome, VerifiedPack, stage_pack, verify_pack,
};
use weavon_companion_ipc::{
    CompanionHost, Digest32, Error, Frame, FrameDecoder, Fuel, Request, Result, decode_frame,
    encode_frame,
    frame::MAX_HEADER,
    protocol::{Grant, Identity, Installation, JobMeta, Message, Operation, Peer, Sender, Session},
    records::{self, BrotliStage, Record, RecordLimits},
    schema::{SignedOperations, signed_operations},
};

const CHILD: &str = "WEAVON_COMPANION_CHILD";
const MAX_STDERR: u64 = 64 * 1024;

/// A local host with an explicit directory and root keys. A call never installs a pack.
#[derive(Debug)]
pub struct InstalledHost {
    dir: PathBuf,
    roots: RootKeyRing,
}

struct VerifiedPeer {
    peer: Peer,
    version: String,
    generation: u64,
    executable_sha256: Digest32,
    installed_version: String,
    installed_generation: u64,
    measured: Digest32,
    program: PathBuf,
    folder: PathBuf,
    signed: SignedOperations,
}

impl VerifiedPeer {
    fn session(&self) -> Result<Session<'_>> {
        let identity = Identity {
            peer: self.peer,
            version: &self.version,
            generation: self.generation,
            executable_sha256: self.executable_sha256,
        };
        Session::new(
            WEAVON_VERSION,
            identity,
            &self.signed.ops,
            Installation {
                actual: Identity {
                    peer: self.peer,
                    version: &self.installed_version,
                    generation: self.installed_generation,
                    executable_sha256: self.measured,
                },
                signature_valid: true,
                revoked: false,
                host_version_supported: true,
            },
        )
    }
}

fn bad_pack() -> PackError {
    PackError::InvalidManifest("Invalid native companion".into())
}

fn check_pack(
    peer: Peer,
    pack: &VerifiedPack,
    source: &dyn ByteSource,
) -> Result<SignedOperations> {
    let manifest = pack.manifest();
    if manifest.name.as_str() != peer.name() || manifest.companion_program().is_none() {
        return Err(Error::UnverifiedPeer);
    }
    manifest
        .check_host(
            WEAVON_VERSION,
            ocr::target_of_this_computer().as_deref(),
            false,
        )
        .map_err(|_| Error::VersionMismatch)?;
    let bytes = pack
        .read_file(source, "companion.json", MAX_HEADER)
        .map_err(|_| Error::UnverifiedPeer)?;
    let descriptor = signed_operations(peer, &bytes)?;
    if descriptor.ops.contains(&Operation::InvoiceXml) {
        descriptor.invoice()?;
    }
    Ok(descriptor)
}

impl InstalledHost {
    /// Use only the directory and root keys selected by the application.
    pub fn new(dir: PathBuf, roots: RootKeyRing) -> Self {
        Self { dir, roots }
    }

    /// Require both a pack path and valid root keys before resolving any peer.
    pub fn from_env() -> Result<Self> {
        let dir = std::env::var_os(pack_loader::PACK_PATH_VARIABLE)
            .filter(|path| !path.is_empty())
            .ok_or(Error::UnverifiedPeer)?;
        let roots = pack_loader::trusted_roots().map_err(|_| Error::UnverifiedPeer)?;
        Ok(Self::new(dir.into(), roots))
    }

    /// Import a named companion from a local directory containing the signed
    /// index and its pack. This is the caller's explicit install action.
    #[inline(never)]
    pub fn install_from(&self, peer: Peer, from: &Path) -> std::result::Result<(), PackError> {
        let store = FsPackStore::new(&self.dir);
        let limits = PackLimits::default();
        let read = |name: &str, limit: u64| -> io::Result<Vec<u8>> {
            let mut bytes = Vec::new();
            weavon::open_regular_nofollow(&from.join(name))?
                .take(limit + 1)
                .read_to_end(&mut bytes)?;
            Ok(bytes)
        };
        let bytes = read("index.json", limits.max_index_bytes)?;
        let signature = read("index.json.sig", SIGNATURE_LEN as u64)?;
        let index = store.check_index(&self.roots, &bytes, &signature, &limits)?;
        let name = PackName::new(peer.name())?;
        let mut download = weavon::open_regular_nofollow(
            &from.join(weavon_data::concat2(name.as_str(), ".wvpk")),
        )?;
        let mut staged = pack_loader::StagedInstall::new(&store);
        let mut accept = |pack: &VerifiedPack, source: &dyn ByteSource| {
            check_pack(peer, pack, source).map_err(|_| bad_pack())?;
            if let Some(folder) = ocr::unpack(&self.dir, pack, source)? {
                staged.folders.push(folder);
            }
            Ok(())
        };
        let pack = match stage_pack(&store, &index, &name, &mut download, &limits, &mut accept)? {
            StageOutcome::Staged(pack, file) => {
                staged.packs.push((name.clone(), file));
                pack
            }
            StageOutcome::AlreadyInstalled(pack) => pack,
        };
        staged.commit(&self.roots, &bytes, &signature, &limits)?;
        ocr::remove_unpacked(&self.dir, &name, Some(&pack))?;
        Ok(())
    }

    /// Decode each distinct stage with press and pass the checked transcript to proof.
    /// A supplied transcript must match the replay at every use site.
    pub fn glyphs(&self, request: Request<'_>, stages: &[(&[u8], usize)]) -> Result<Vec<u8>> {
        let JobMeta::PdfGlyphs {
            policy_sha256,
            references_sha256,
            transcript_bytes,
        } = request.meta
        else {
            return Err(Error::UnsupportedOperation);
        };
        let deadline = deadline(request)?;
        let mut fuel = budget(request.grant);
        let mut distinct: Vec<(Digest32, (&[u8], usize))> = Vec::new();
        fuel.reserve(std::mem::size_of_val(stages))?;
        let mut uses = Vec::new();
        for &(coded, cap) in stages {
            fuel.step(coded.len())?;
            let key = Digest32::from_bytes(*weavon::revision::Sha256Digest::of(coded).as_bytes());
            match distinct.binary_search_by_key(&key, |&(k, _)| k) {
                Ok(i) => distinct[i].1.1 = distinct[i].1.1.min(cap),
                Err(i) => distinct.insert(i, (key, (coded, cap))),
            }
            if transcript_bytes != 0 {
                uses.push(BrotliStage {
                    coded,
                    decoded_cap: cap,
                    regenerated: None,
                });
            }
        }
        let primary = if transcript_bytes == 0 {
            request.body
        } else {
            records::verify_pdf_glyphs(
                request.body,
                transcript_bytes,
                limits(request),
                &uses,
                &mut fuel,
            )?
            .primary
        };
        if distinct.is_empty() {
            return self.run(request, deadline);
        }
        let max = records::MAX_PDF_BODY.min(request.grant.bytes);
        let mut remaining = max
            .checked_sub(primary.len() as u64)
            .ok_or(Error::BodyLimit)?;
        let mut decoded = Vec::with_capacity(distinct.len());
        for (key, (coded, cap)) in distinct {
            remaining = remaining
                .checked_sub(records::RECORD_HEADER as u64)
                .ok_or(Error::SuffixLimit)?;
            let grant = stage_grant(request.grant, time_left(deadline)?, cap, remaining)?;
            let bytes = self.run(
                Request {
                    meta: JobMeta::PdfBrotli,
                    body: coded,
                    grant,
                },
                deadline,
            )?;
            remaining = remaining
                .checked_sub(bytes.len() as u64)
                .ok_or(Error::SuffixLimit)?;
            decoded.push((key, bytes));
        }
        let records = decoded
            .iter()
            .map(|(key, bytes)| Record { key: *key, bytes })
            .collect::<Vec<_>>();
        let limits = RecordLimits {
            max_suffix: max as usize,
            max_record: max as usize,
        };
        let body = records::encode_records(primary, &records, limits, max, &mut fuel)?;
        if transcript_bytes != 0 && request.body != body {
            return Err(Error::ReplayMismatch);
        }
        let meta = JobMeta::PdfGlyphs {
            policy_sha256,
            references_sha256,
            transcript_bytes: (body.len() - primary.len()) as u64,
        };
        self.run(
            Request {
                meta,
                body: &body,
                ..request
            },
            deadline,
        )
    }

    fn verified(&self, peer: Peer) -> Result<VerifiedPeer> {
        let dir = std::path::absolute(&self.dir).map_err(|_| Error::Io)?;
        let store = FsPackStore::new(&dir);
        let caps = PackLimits::default();
        let kept = || {
            store
                .kept_index(&self.roots, &caps)
                .ok()
                .flatten()
                .ok_or(Error::UnverifiedPeer)
        };
        let index = kept()?;
        let name = PackName::new(peer.name()).map_err(|_| Error::InvalidName)?;
        let entry = index.pack(&name).ok_or(Error::UnverifiedPeer)?;
        let source = store
            .open_installed(&name)
            .ok()
            .flatten()
            .ok_or(Error::UnverifiedPeer)?;
        let pack =
            verify_pack(&*source, &index, Some(entry), &caps).map_err(|_| Error::UnverifiedPeer)?;
        let signed = check_pack(peer, &pack, &*source)?;
        let manifest = pack.manifest();
        let folder = ocr::unpacked_dir(&dir, &pack);
        let program = manifest.companion_program().ok_or(Error::UnverifiedPeer)?;
        let file = manifest.file(program).ok_or(Error::UnverifiedPeer)?;
        let measured = ocr::check_unpacked(&folder, manifest)
            .map_err(|_| Error::UnverifiedPeer)?
            .ok_or(Error::UnverifiedPeer)?;
        Ok(VerifiedPeer {
            peer,
            version: entry.version.clone(),
            generation: index.sequence,
            executable_sha256: Digest32::from_bytes(*file.sha256.as_bytes()),
            installed_version: manifest.version.clone(),
            installed_generation: kept()?.sequence,
            measured: Digest32::from_bytes(measured),
            program: folder.join(program),
            folder,
            signed,
        })
    }

    pub(crate) fn invoice(&self) -> Result<SignedOperations> {
        let peer = self.verified(Peer::Press)?;
        peer.session()?;
        if !peer.signed.ops.contains(&Operation::InvoiceXml) {
            return Err(Error::UnsupportedOperation);
        }
        Ok(peer.signed)
    }

    fn run(&self, request: Request<'_>, deadline: Instant) -> Result<Vec<u8>> {
        Ok(self.run_metered(request, deadline)?.bytes)
    }

    fn run_metered(&self, request: Request<'_>, deadline: Instant) -> Result<Reply> {
        if std::env::var_os(CHILD).is_some() {
            return Err(Error::NestedCall);
        }
        check_job(request)?;
        let op = request.meta.operation();
        let peer = op.owner();
        let checked = self.verified(peer)?;
        let signed = &checked.signed;
        if !signed.ops.contains(&op) {
            return Err(Error::UnsupportedOperation);
        }
        if let JobMeta::PdfGlyphs {
            policy_sha256,
            references_sha256,
            ..
        } = request.meta
            && let Some(pins) = signed.glyphs
            && pins != (policy_sha256, references_sha256)
        {
            return Err(Error::DescriptorMismatch);
        }
        let mut command = Command::new(&checked.program);
        command.env_clear();
        if let JobMeta::InvoiceXml(meta) = request.meta {
            let invoice = records::verify_invoice_xml(
                request.body,
                meta,
                signed.invoice()?,
                limits(request),
                &mut budget(request.grant),
            )?;
            if let Some(policy) = &signed.invoice_policy {
                if !policy.applicable
                    || policy.engine_build != checked.executable_sha256
                    || policy
                        .members
                        .iter()
                        .any(|member| invoice.member(member).is_none())
                {
                    return Err(Error::DescriptorMismatch);
                }
                command.env(
                    "WEAVON_PRESS_CONFIG",
                    weavon_data::concat3(r#"{"invoice":"#, &policy.descriptor, "}"),
                );
            }
        }
        let mut session = checked.session()?;
        time_left(deadline)?;
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        let mut child = command
            .current_dir(&checked.folder)
            .env(CHILD, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|_| Error::Io)?;
        #[cfg(unix)]
        let (status, outcome) = exchange_unix(&mut child, &mut session, request, deadline)?;
        #[cfg(not(unix))]
        let (status, outcome) = thread::scope(|scope| {
            exchange_threads(scope, &mut child, &mut session, request, deadline).inspect_err(|_| {
                let _ = child.kill();
                let _ = child.wait();
            })
        })?;
        session.finish(status.success())?;
        outcome
    }
}

impl CompanionHost for InstalledHost {
    fn call(&self, request: Request<'_>) -> Result<Vec<u8>> {
        if let JobMeta::PdfGlyphs { .. } = request.meta {
            return self.glyphs(request, &[]);
        }
        self.run(request, deadline(request)?)
    }
}

fn budget(grant: Grant) -> Fuel {
    Fuel::new(
        usize::try_from(grant.bytes).unwrap_or(usize::MAX),
        usize::try_from(grant.steps).unwrap_or(usize::MAX),
        usize::from(grant.depth).min(64),
    )
}

fn limits(request: Request<'_>) -> RecordLimits {
    let max_suffix = request.body.len().min(budget(request.grant).bytes_left());
    RecordLimits {
        max_record: max_suffix,
        max_suffix,
    }
}

fn check_job(request: Request<'_>) -> Result<()> {
    let (input, output) = request.meta.operation().limits();
    let grant = request.grant;
    if grant.bytes == 0
        || grant.depth == 0
        || grant.steps == 0
        || grant.ms == 0
        || grant.max_out == 0
        || grant.max_out > output
    {
        return Err(Error::InvalidGrant);
    }
    if request.body.len() as u64 > input.min(grant.bytes) {
        return Err(Error::BodyLimit);
    }
    Ok(())
}

fn deadline(request: Request<'_>) -> Result<Instant> {
    check_job(request)?;
    Instant::now()
        .checked_add(Duration::from_millis(request.grant.ms))
        .ok_or(Error::InvalidGrant)
}

fn time_left(deadline: Instant) -> Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|left| !left.is_zero())
        .ok_or(Error::Deadline)
}

fn stage_grant(mut grant: Grant, left: Duration, cap: usize, remaining: u64) -> Result<Grant> {
    if left.is_zero() {
        return Err(Error::Deadline);
    }
    if cap == 0 {
        return Err(Error::DecodedLimit);
    }
    if remaining == 0 {
        return Err(Error::SuffixLimit);
    }
    grant.ms = left
        .as_nanos()
        .div_ceil(1_000_000)
        .try_into()
        .map_err(|_| Error::Overflow)?;
    grant.max_out = (cap as u64)
        .min(remaining)
        .min(Operation::PdfBrotli.limits().1);
    Ok(grant)
}

#[cfg(not(unix))]
enum Event {
    Bytes(Vec<u8>),
    End,
    Stderr,
    Sent,
    Failed(Error),
}

#[cfg(not(unix))]
struct Pipes {
    events: Receiver<Event>,
    send: mpsc::SyncSender<Vec<u8>>,
    stderr: bool,
    sent: bool,
    deadline: Instant,
}

#[cfg(not(unix))]
impl Pipes {
    fn open<'scope>(
        scope: &'scope thread::Scope<'scope, '_>,
        child: &mut Child,
        deadline: Instant,
    ) -> Result<Self> {
        let mut stdin = child.stdin.take().ok_or(Error::Io)?;
        let mut stdout = child.stdout.take().ok_or(Error::Io)?;
        let stderr = child.stderr.take().ok_or(Error::Io)?;
        let (tx, events) = mpsc::sync_channel(4);
        let (send, input) = mpsc::sync_channel::<Vec<u8>>(2);
        let reader = tx.clone();
        thread::Builder::new()
            .spawn_scoped(scope, move || {
                loop {
                    let mut buf = vec![0; 16384];
                    let event = match stdout.read(&mut buf) {
                        Ok(0) => Event::End,
                        Ok(n) => {
                            buf.truncate(n);
                            Event::Bytes(buf)
                        }
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        Err(_) => Event::Failed(Error::Io),
                    };
                    let end = !matches!(event, Event::Bytes(_));
                    if reader.send(event).is_err() || end {
                        break;
                    }
                }
            })
            .map_err(|_| Error::Io)?;
        let writer = tx.clone();
        thread::Builder::new()
            .spawn_scoped(scope, move || {
                for _ in 0..2 {
                    let Ok(bytes) = input.recv() else { return };
                    if stdin.write_all(&bytes).is_err() {
                        let _ = writer.send(Event::Failed(Error::Io));
                        return;
                    }
                }
                drop(stdin);
                let _ = writer.send(Event::Sent);
            })
            .map_err(|_| Error::Io)?;
        thread::Builder::new()
            .spawn_scoped(scope, move || {
                let event = match io::copy(&mut stderr.take(MAX_STDERR + 1), &mut io::sink()) {
                    Ok(count) if count <= MAX_STDERR => Event::Stderr,
                    Ok(_) => Event::Failed(Error::StderrLimit),
                    Err(_) => Event::Failed(Error::Io),
                };
                let _ = tx.send(event);
            })
            .map_err(|_| Error::Io)?;
        Ok(Self {
            events,
            send,
            stderr: false,
            sent: false,
            deadline,
        })
    }

    fn read(&mut self, at_end: bool) -> Result<Option<Vec<u8>>> {
        while !at_end || !self.sent || !self.stderr {
            match self
                .events
                .recv_timeout(time_left(self.deadline)?)
                .map_err(|error| match error {
                    mpsc::RecvTimeoutError::Timeout => Error::Deadline,
                    mpsc::RecvTimeoutError::Disconnected => Error::Io,
                })? {
                Event::Bytes(bytes) => return Ok(Some(bytes)),
                Event::End => return Ok(None),
                Event::Stderr => self.stderr = true,
                Event::Sent => self.sent = true,
                Event::Failed(error) => return Err(error),
            }
        }
        Ok(None)
    }

    fn frame(&mut self, grant: u64, fuel: &mut Fuel) -> Result<Frame<Vec<u8>>> {
        let mut decoder = FrameDecoder::new(grant, fuel);
        while !decoder.is_complete() {
            let chunk = self.read(false)?.ok_or(Error::Truncated)?;
            decoder.feed(&chunk)?;
        }
        decoder.finish()
    }
}

struct Reply {
    bytes: Vec<u8>,
    steps: u64,
}

fn wait_child(child: &mut Child, deadline: Instant) -> Result<std::process::ExitStatus> {
    loop {
        let left = time_left(deadline)?;
        if let Some(status) = child.try_wait().map_err(|_| Error::Io)? {
            return Ok(status);
        }
        thread::sleep(left.min(Duration::from_millis(1)));
    }
}

#[cfg(unix)]
fn is_retry(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
    )
}

#[cfg(unix)]
fn read_nb(slot: &mut Option<std::fs::File>, buf: &mut [u8]) -> Result<Option<usize>> {
    let Some(file) = slot.as_mut() else {
        return Ok(None);
    };
    match file.read(buf) {
        Ok(0) => {
            *slot = None;
            Ok(None)
        }
        Ok(n) => Ok(Some(n)),
        Err(e) if is_retry(&e) => Ok(None),
        Err(_) => Err(Error::Io),
    }
}

#[cfg(unix)]
struct Io {
    fds: [Option<std::fs::File>; 3],
    stderr_bytes: u64,
    deadline: Instant,
    peer_grant: u64,
}

#[cfg(unix)]
impl Io {
    #[inline(never)]
    fn round(
        &mut self,
        session: &mut Session<'_>,
        header: &[u8],
        body: &[u8],
        host_grant: u64,
        fuel: &mut Fuel,
        close_and_drain: bool,
    ) -> Result<Frame<Vec<u8>>> {
        use nix::errno::Errno;
        use nix::poll::{PollFd, PollFlags, PollTimeout, poll};
        use std::os::fd::AsFd;

        let wire = encode_frame(header, body, host_grant, fuel)?;
        session.accept(Sender::Host, &decode_frame(&wire, host_grant, fuel)?)?;
        let mut decoder =
            FrameDecoder::new(session.body_grant(Sender::Companion, self.peer_grant), fuel);
        let mut out_pos = 0usize;
        let mut buf = [0u8; 8192];
        loop {
            let done_write = out_pos == wire.len();
            if done_write && close_and_drain {
                self.fds[0] = None;
            }
            if !close_and_drain {
                if done_write && decoder.is_complete() {
                    return decoder.finish();
                }
                if self.fds[1].is_none() && !decoder.is_complete() {
                    return Err(Error::Truncated);
                }
            } else if self.fds.iter().all(Option::is_none) {
                return decoder.finish();
            }

            let left = time_left(self.deadline)?;
            let timeout = PollTimeout::from(left.as_millis().clamp(1, u128::from(u16::MAX)) as u16);

            let ready = {
                let mut p = Vec::with_capacity(3);
                let mut slots = [u8::MAX; 3];
                for (idx, flag) in [
                    (0, PollFlags::POLLOUT),
                    (1, PollFlags::POLLIN),
                    (2, PollFlags::POLLIN),
                ] {
                    if (idx != 0 || !done_write)
                        && let Some(file) = self.fds[idx].as_ref()
                    {
                        slots[idx] = p.len() as u8;
                        p.push(PollFd::new(file.as_fd(), flag));
                    }
                }
                match poll(&mut p, timeout) {
                    Ok(0) | Err(Errno::EINTR) => continue,
                    Ok(_) => slots.map(|s| {
                        s != u8::MAX && p[usize::from(s)].revents().is_some_and(|r| !r.is_empty())
                    }),
                    Err(_) => return Err(Error::Io),
                }
            };

            if ready[0]
                && let Some(w) = self.fds[0].as_mut()
            {
                match w.write(&wire[out_pos..]) {
                    Ok(0) => return Err(Error::Io),
                    Ok(n) => out_pos += n,
                    Err(e) if is_retry(&e) => {}
                    Err(_) => return Err(Error::Io),
                }
            }
            if ready[1]
                && let Some(n) = read_nb(&mut self.fds[1], &mut buf)?
            {
                if decoder.is_complete() {
                    return Err(Error::TrailingData);
                }
                decoder.feed(&buf[..n])?;
            }
            if ready[2]
                && let Some(n) = read_nb(&mut self.fds[2], &mut buf)?
            {
                self.stderr_bytes += n as u64;
                if self.stderr_bytes > MAX_STDERR {
                    return Err(Error::StderrLimit);
                }
            }
        }
    }
}

#[cfg(unix)]
#[inline(never)]
fn exchange_unix(
    child: &mut Child,
    session: &mut Session<'_>,
    request: Request<'_>,
    deadline: Instant,
) -> Result<(std::process::ExitStatus, Result<Reply>)> {
    use nix::errno::Errno;
    use nix::fcntl::{FcntlArg, OFlag, fcntl};
    use nix::poll::{PollFd, PollFlags, PollTimeout, poll};
    use std::fs::File;
    use std::os::fd::{AsFd, OwnedFd};

    let raw = [
        OwnedFd::from(child.stdin.take().ok_or(Error::Io)?),
        OwnedFd::from(child.stdout.take().ok_or(Error::Io)?),
        OwnedFd::from(child.stderr.take().ok_or(Error::Io)?),
    ];
    for fd in &raw {
        let flags = fcntl(fd.as_fd(), FcntlArg::F_GETFL).map_err(|_| Error::Io)?;
        fcntl(
            fd.as_fd(),
            FcntlArg::F_SETFL(OFlag::from_bits_truncate(flags) | OFlag::O_NONBLOCK),
        )
        .map_err(|_| Error::Io)?;
    }
    let (input, output) = request.meta.operation().limits();
    let mut pipes = Io {
        fds: raw.map(|fd| Some(File::from(fd))),
        stderr_bytes: 0,
        deadline,
        peer_grant: output,
    };
    let mut fuel = Fuel::new(
        (input + output) as usize + (1 << 20),
        (input * 2 + output) as usize + (1 << 20),
        16,
    );
    let result = (|| {
        let ready = pipes.round(
            session,
            session.hello().as_bytes(),
            &[],
            0,
            &mut fuel,
            false,
        )?;
        session.accept(Sender::Companion, &ready)?;

        let grant = session.body_grant(Sender::Host, input.min(request.grant.bytes));
        let header = request.header()?;
        let response = pipes.round(
            session,
            header.as_bytes(),
            request.body,
            grant,
            &mut fuel,
            true,
        )?;
        let outcome = match session.accept(Sender::Companion, &response)? {
            Message::Done { steps_used, .. } => Ok(Reply {
                bytes: response.body().to_vec(),
                steps: steps_used,
            }),
            Message::Fail { code, .. } => Err(Error::PeerFailed(code)),
            _ => return Err(Error::UnexpectedMessage),
        };
        Ok((wait_child(child, deadline)?, outcome))
    })();
    if result.is_err() {
        pipes.fds[0] = None;
        if let Ok(pid) = i32::try_from(child.id())
            && pid > 0
        {
            use nix::sys::signal::{Signal, killpg};
            let _ = killpg(nix::unistd::Pid::from_raw(pid), Signal::SIGKILL);
        }
        let _ = child.kill();
        let _ = child.wait();
        let mut buf = [0u8; 256];
        let drain_until = Instant::now() + Duration::from_secs(1);
        while pipes.fds[1].is_some() || pipes.fds[2].is_some() {
            let Some(left) = drain_until
                .checked_duration_since(Instant::now())
                .filter(|d| !d.is_zero())
            else {
                break;
            };
            let timeout = PollTimeout::from(left.as_millis().clamp(1, 100) as u16);
            let poll_res = {
                let mut p = Vec::with_capacity(2);
                for fd in pipes.fds[1..].iter().flatten() {
                    p.push(PollFd::new(fd.as_fd(), PollFlags::POLLIN));
                }
                poll(&mut p, timeout)
            };
            if matches!(poll_res, Err(e) if e != Errno::EINTR) {
                break;
            }
            for slot in &mut pipes.fds[1..] {
                if read_nb(slot, &mut buf).is_err() {
                    *slot = None;
                }
            }
        }
    }
    result
}

#[cfg(not(unix))]
fn exchange_threads<'scope>(
    scope: &'scope thread::Scope<'scope, '_>,
    child: &mut Child,
    session: &mut Session<'_>,
    request: Request<'_>,
    deadline: Instant,
) -> Result<(std::process::ExitStatus, Result<Reply>)> {
    let mut pipes = Pipes::open(scope, child, deadline)?;
    let (input, output) = request.meta.operation().limits();
    let mut fuel = Fuel::new(
        (input + output) as usize + (1 << 20),
        (input * 2 + output) as usize + (1 << 20),
        16,
    );
    let hello = encode_frame(session.hello().as_bytes(), &[], 0, &mut fuel)?;
    session.accept(Sender::Host, &decode_frame(&hello, 0, &mut fuel)?)?;
    pipes.send.send(hello).map_err(|_| Error::Io)?;
    let ready = pipes.frame(session.body_grant(Sender::Companion, output), &mut fuel)?;
    session.accept(Sender::Companion, &ready)?;

    let grant = session.body_grant(Sender::Host, input.min(request.grant.bytes));
    let job = encode_frame(request.header()?.as_bytes(), request.body, grant, &mut fuel)?;
    session.accept(Sender::Host, &decode_frame(&job, grant, &mut fuel)?)?;
    time_left(deadline)?;
    pipes.send.send(job).map_err(|_| Error::Io)?;
    let response = pipes.frame(session.body_grant(Sender::Companion, output), &mut fuel)?;
    let outcome = match session.accept(Sender::Companion, &response)? {
        Message::Done { steps_used, .. } => Ok(Reply {
            bytes: response.body().to_vec(),
            steps: steps_used,
        }),
        Message::Fail { code, .. } => Err(Error::PeerFailed(code)),
        _ => return Err(Error::UnexpectedMessage),
    };
    if pipes.read(false)?.is_some() {
        return Err(Error::TrailingData);
    }
    pipes.read(true)?;
    let status = wait_child(child, deadline)?;
    Ok((status, outcome))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_deadlines_keep_positive_fractions_of_a_millisecond() -> Result<()> {
        let grant = Grant {
            bytes: 1024,
            max_out: 64,
            depth: 8,
            steps: 64,
            ms: 2,
        };
        let stage = |ns| stage_grant(grant, Duration::from_nanos(ns), 64, 32);
        assert_eq!(stage(0), Err(Error::Deadline));
        for ns in [1, 999_999, 1_000_000] {
            assert_eq!(stage(ns)?.ms, 1);
        }
        assert_eq!(stage(1_000_001)?.ms, 2);
        assert_eq!(stage(1)?.max_out, 32);
        Ok(())
    }
}
