use crate::Result;
use std::io::{self, Read as _};
use std::path::Path;
use std::sync::OnceLock;

use weavon::ast::json::{JsonTape, JsonWriter};
use weavon::pack::{PublicKey, Signature, SigningKey};
use weavon::revision::Sha256Digest;
use weavon::shared::Sha256Hasher;
use weavon::{Diagnostic, DiagnosticFormat, Host, Severity, SourceMap};
use weavon_archive::media::{base64_decode, base64_encode};
use weavon_archive::zip::ArchiveWriter;

use super::super::document::note;
use super::Report;

const DOMAIN: &[u8] = b"weavon.check.evidence.v1\0";
const SCHEMA: &str = "weavon.check.evidence";
const MAX_SOURCE: usize = 64 << 20;
const MAX_RECORD: usize = 8 << 20;
const MAX_BUNDLE: usize = MAX_SOURCE + MAX_RECORD + 1024;
const MAX_KEY: usize = 66;
const MAX_VALUES: usize = 1 << 20;
const MAX_BINARY_BYTES: u64 = 512 << 20;

static CURRENT_BINARY_SHA256: OnceLock<String> = OnceLock::new();

#[inline(never)]
pub(in crate::subcommands) fn current_binary_sha256() -> Result<String> {
    if let Some(digest) = CURRENT_BINARY_SHA256.get() {
        return Ok(digest.clone());
    }
    #[cfg(target_os = "linux")]
    let (label, mut file) = {
        let label = "/proc/self/exe".to_owned();
        let file =
            std::fs::File::open(&label).map_err(|e| crate::io_error(&label, "readFile", &e))?;
        (label, file)
    };
    #[cfg(not(target_os = "linux"))]
    let (label, mut file) = {
        let exe =
            std::env::current_exe().map_err(|e| crate::io_error("weavon", "current_exe", &e))?;
        let resolved = exe.canonicalize().unwrap_or(exe);
        let label = resolved.to_string_lossy().into_owned();
        let file = weavon::open_regular_nofollow(&resolved)
            .map_err(|e| crate::io_error(&label, "readFile", &e))?;
        (label, file)
    };
    let io_err = |e: io::Error| crate::io_error(&label, "readFile", &e);
    let meta = file.metadata().map_err(io_err)?;
    if !meta.is_file() || meta.len() > MAX_BINARY_BYTES {
        return Err(io_err!(
            "The running executable is not a bounded regular file."
        ));
    }
    let mut hasher = Sha256Hasher::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buf).map_err(io_err)?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    let hex = Sha256Digest::from_bytes(hasher.finish()).to_string();
    let _ = CURRENT_BINARY_SHA256.set(hex.clone());
    Ok(hex)
}

#[inline(never)]
fn output_digest(findings: &str, audit: Option<&str>) -> String {
    let mut hasher = Sha256Hasher::new();
    hasher.update(findings.as_bytes());
    if let Some(audit) = audit {
        hasher.update(b"\0");
        hasher.update(audit.as_bytes());
    }
    Sha256Digest::from_bytes(hasher.finish()).to_string()
}

#[inline(never)]
fn compact_json_str(raw: &str) -> String {
    JsonTape::parse_with_max_values(raw.as_bytes(), MAX_VALUES)
        .map(|tape| tape.root().to_compact_json())
        .unwrap_or_else(|_| raw.to_owned())
}

fn is_lower_sha256_hex(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn safe_name(name: &str) -> bool {
    name.len() <= 255 && !name.contains("..") && weavon::is_safe_media_segment(name)
}

#[inline(never)]
fn record(
    name: &str,
    source: &[u8],
    report: &Report,
    checks: &[&str],
    timestamp: i64,
    binary_sha256: &str,
) -> String {
    let input_sha256 = weavon::shared::sha256_hex(source);
    let findings = report.findings(DiagnosticFormat::Json);
    let findings_raw = findings.as_deref().unwrap_or("[]").trim_end();
    let findings_compact = compact_json_str(findings_raw);
    let audit = report.audit(DiagnosticFormat::Json);
    let audit_raw = audit.as_deref().map(str::trim_end);
    let audit_compact = audit_raw.map(compact_json_str);
    let output_sha256 = output_digest(&findings_compact, audit_compact.as_deref());
    let mut json = JsonWriter::new();
    json.object(|out| {
        out.field_str("schema", SCHEMA)
            .field_u64("version", 1)
            .field_str("tool_version", weavon::WEAVON_VERSION)
            .field_str("checker_version", weavon::WEAVON_VERSION)
            .field_str("binary_sha256", binary_sha256)
            .field_str("source", name)
            .field_str("sha256", &input_sha256)
            .field_str("input_sha256", &input_sha256)
            .field_str("output_sha256", &output_sha256)
            .field_i64("timestamp", timestamp);
        out.field("checks", |out| {
            out.array(|out| {
                for check in checks {
                    out.item_str(check);
                }
            });
        });
        out.field_raw("findings", findings_raw);
        if let Some(audit_raw) = audit_raw {
            out.field_raw("audit", audit_raw);
        }
    });
    json.into_string()
}

#[inline(never)]
fn archive(
    name: &str,
    source: &[u8],
    record: &[u8],
    key: PublicKey,
    signature: &Signature,
) -> Option<Vec<u8>> {
    let mut seal = [0; 96];
    seal[..32].copy_from_slice(key.as_bytes());
    seal[32..].copy_from_slice(&signature.to_bytes());
    let mut zip = ArchiveWriter::new();
    zip.write_stored(&weavon_data::concat2("source/", name), source)
        .ok()?;
    zip.write_stored("record.json", record).ok()?;
    zip.write_stored("signature.txt", base64_encode(&seal).as_bytes())
        .ok()?;
    zip.finish().ok()
}

#[inline(never)]
fn key_bytes(path: &str, sandbox: bool) -> Result<[u8; 32]> {
    let mut data = match sandbox {
        true => super::read_in_folder(path, MAX_KEY as u64)?,
        false => weavon::read_regular_nofollow_file(Path::new(path), Some(MAX_KEY))
            .map_err(|e| crate::io_error(path, "readFile", &e))?,
    };
    let key = data.as_slice().try_into().ok().or_else(|| {
        let hex = std::str::from_utf8(&data).ok()?.trim_end();
        Some(
            *hex.to_ascii_lowercase()
                .parse::<Sha256Digest>()
                .ok()?
                .as_bytes(),
        )
    });
    data.fill(0);
    std::hint::black_box(&data);
    key.ok_or_else(|| opt_err!("Give an Ed25519 key file with 32 bytes or 64 hexadecimal digits."))
}

/// Returns the seconds since 1970 of `SOURCE_DATE_EPOCH` or of the clock.
pub(in crate::subcommands) fn current_time() -> Result<i64> {
    match std::env::var_os("SOURCE_DATE_EPOCH") {
        Some(value) => value
            .to_str()
            .and_then(|value| value.trim().parse().ok())
            .ok_or_else(|| {
                opt_err!("SOURCE_DATE_EPOCH must be a whole number of seconds since 1970, for example 1700000000.")
            }),
        None => Ok(weavon::NativeHost.current_time().unix_seconds),
    }
}

/// Reads the input of a bundle, up to the size that a bundle can hold.
pub(super) fn snapshot(input: &str, sandbox: bool) -> Result<Vec<u8>> {
    if sandbox && !super::is_stdin(Some(input)) {
        return super::read_in_folder(input, MAX_SOURCE as u64);
    }
    let mut context = super::native_context();
    context.limits.max_input_size = MAX_SOURCE as u64;
    super::read_bytes(Some(input), &mut context)
}

pub(super) fn bundle(path: &str) -> Result<&str> {
    if path == "-" {
        return Err(opt_err!(
            "--evidence needs the path of a bundle file, not - for standard input."
        ));
    }
    Ok(path)
}

#[inline(never)]
pub(super) fn write(
    path: &str,
    key: Option<&str>,
    sandbox: bool,
    input: &str,
    source: &[u8],
    report: &Report,
    checks: &[&str],
) -> Result<()> {
    let name = Path::new(input)
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| *n != "-" && safe_name(n))
        .unwrap_or("input");
    let binary_sha256 = current_binary_sha256()?;
    let record = record(
        name,
        source,
        report,
        checks,
        current_time()?,
        &binary_sha256,
    );
    if record.len() > MAX_RECORD
        || JsonTape::parse_with_max_values(record.as_bytes(), MAX_VALUES).is_err()
    {
        return Err(io_err!("The findings exceed the evidence record limits."));
    }
    let mut seed = [0; 32];
    if let Some(file) = key {
        seed = key_bytes(file, sandbox)?;
    } else {
        getrandom::fill(&mut seed)
            .map_err(|_| io_err!("Cannot generate an Ed25519 signing key."))?;
    }
    let key = SigningKey::from_seed(seed);
    seed.fill(0);
    std::hint::black_box(&seed);
    let signature = key.sign_with_domain(DOMAIN, record.as_bytes());
    let bytes = archive(
        name,
        source,
        record.as_bytes(),
        key.public_key(),
        &signature,
    )
    .ok_or_else(|| io_err!("Cannot create the evidence bundle."))?;
    publish(Path::new(path), &bytes).map_err(|e| crate::io_error(path, "write evidence", &e))
}

#[inline(never)]
fn member<'a>(bytes: &mut &'a [u8], max: usize) -> Option<(&'a str, &'a [u8])> {
    let (header, rest) = bytes.split_first_chunk::<30>()?;
    let size = u32::from_le_bytes(header[18..22].try_into().ok()?) as usize;
    let len = u16::from_le_bytes([header[26], header[27]]);
    if size > max {
        return None;
    }
    let (name, rest) = rest.split_at_checked(usize::from(len))?;
    let (data, rest) = rest.split_at_checked(size)?;
    *bytes = rest;
    Some((std::str::from_utf8(name).ok()?, data))
}

#[derive(Debug, PartialEq, Eq)]
enum StructureOutcome {
    Valid {
        signer: PublicKey,
        binary_sha256: String,
    },
    MissingBinaryBinding,
    Invalid,
}

#[cfg(test)]
#[derive(Debug, PartialEq, Eq)]
enum VerifyOutcome {
    Valid(PublicKey),
    MissingBinaryBinding,
    Invalid,
    BinaryMismatch { recorded: String, expected: String },
}

#[cfg(test)]
fn verify_bytes(bytes: &[u8], expected_binary_sha256: &str) -> VerifyOutcome {
    match verify_structure(bytes) {
        StructureOutcome::Invalid => VerifyOutcome::Invalid,
        StructureOutcome::MissingBinaryBinding => VerifyOutcome::MissingBinaryBinding,
        StructureOutcome::Valid {
            signer,
            binary_sha256,
        } => {
            if binary_sha256 != expected_binary_sha256 {
                VerifyOutcome::BinaryMismatch {
                    recorded: binary_sha256,
                    expected: expected_binary_sha256.to_owned(),
                }
            } else {
                VerifyOutcome::Valid(signer)
            }
        }
    }
}

#[inline(never)]
fn verify_structure(bytes: &[u8]) -> StructureOutcome {
    verify_structure_inner(bytes).unwrap_or(StructureOutcome::Invalid)
}

#[cold]
#[inline(never)]
fn verify_structure_inner(bytes: &[u8]) -> Option<StructureOutcome> {
    let mut entries = bytes;
    let (path, source) = member(&mut entries, MAX_SOURCE)?;
    let (_, record) = member(&mut entries, MAX_RECORD)?;
    let (_, seal) = member(&mut entries, 128)?;
    let name = path.strip_prefix("source/")?;
    if !safe_name(name) {
        return None;
    }
    let seal = base64_decode(std::str::from_utf8(seal).ok()?)?;
    let (public, signed) = seal.split_at_checked(32)?;
    let key = PublicKey::from_bytes(public.try_into().ok()?);
    let signature = Signature::from_slice(signed)?;
    if archive(name, source, record, key, &signature)? != bytes {
        return None;
    }
    key.verify_with_domain(DOMAIN, record, &signature).ok()?;
    let tape = JsonTape::parse_with_max_values(record, MAX_VALUES).ok()?;
    let root = tape.root();
    let actual_input = weavon::shared::sha256_hex(source);
    root.lookup("timestamp")?.as_i64()?;
    let findings_val = root.lookup("findings")?;
    findings_val.as_array()?;
    if root.lookup("schema")?.as_str()? != SCHEMA
        || root.lookup("version")?.as_u64()? != 1
        || root.lookup("source")?.as_str()? != name
        || root.lookup("sha256")?.as_str()? != actual_input
    {
        return None;
    }
    let audit = root.lookup("audit");
    if let Some(loss) = audit {
        loss.as_object()?;
    }
    let checks = root.lookup("checks");
    if let Some(checks) = checks {
        checks.as_array()?;
        if !checks.items().all(|check| check.as_str().is_some()) {
            return None;
        }
    }
    let tool = root.lookup("tool_version");
    let tool_str = match tool {
        Some(v) => Some(v.as_str()?),
        None => None,
    };
    let optional = [audit, checks, tool].iter().filter(|v| v.is_some()).count();

    let binary_opt = root.lookup("binary_sha256");
    let input_opt = root.lookup("input_sha256");
    let output_opt = root.lookup("output_sha256");
    let checker_opt = root.lookup("checker_version");
    let present_binding = [binary_opt, input_opt, output_opt, checker_opt]
        .iter()
        .filter(|v| v.is_some())
        .count();
    if present_binding < 4 {
        return (root.len() == 6 + optional + present_binding)
            .then_some(StructureOutcome::MissingBinaryBinding);
    }
    let checker_version = checker_opt?.as_str()?;
    let tool_version = tool_str?;
    if checker_version.is_empty() || tool_version != checker_version {
        return None;
    }
    let recorded_binary = binary_opt?.as_str()?;
    if !is_lower_sha256_hex(recorded_binary) {
        return None;
    }
    let recorded_input = input_opt?.as_str()?;
    let recorded_output = output_opt?.as_str()?;
    let compact_findings = findings_val.to_compact_json();
    let compact_audit = audit.map(|v| v.to_compact_json());
    if recorded_input != actual_input
        || recorded_output != output_digest(&compact_findings, compact_audit.as_deref())
        || root.len() != 10 + optional
    {
        return None;
    }
    Some(StructureOutcome::Valid {
        signer: key,
        binary_sha256: recorded_binary.to_owned(),
    })
}

#[inline(never)]
fn parse_expected_binary(expected: Option<&str>) -> Result<String> {
    match expected {
        Some(raw) => raw
            .trim()
            .to_ascii_lowercase()
            .parse::<Sha256Digest>()
            .map(|digest| digest.to_string())
            .map_err(|_| opt_err!("Give 64 hexadecimal digits for --expected-binary-sha256.")),
        None => current_binary_sha256(),
    }
}

#[inline(never)]
pub(super) fn verify(
    path: &str,
    pin: Option<&str>,
    expected_binary: Option<&str>,
    format: DiagnosticFormat,
) -> Result<i32> {
    let explicit_binary = expected_binary.is_some();
    let expected_binary = parse_expected_binary(expected_binary)?;
    let pinned = pin.map(|file| key_bytes(file, false)).transpose()?;
    let bytes =
        weavon::read_regular_nofollow_file(Path::new(path), Some(MAX_BUNDLE)).map_err(|e| {
            if Path::new(path)
                .symlink_metadata()
                .is_ok_and(|meta| meta.is_symlink())
            {
                io_err!(
                    "{} is a symbolic link. Give the path of the evidence bundle itself.",
                    path
                )
            } else {
                crate::io_error(path, "readFile", &e)
            }
        })?;
    let (severity, message) = match verify_structure(&bytes) {
        StructureOutcome::Invalid => (
            Severity::Error,
            cold!("The evidence bundle is invalid or has changed.").to_owned(),
        ),
        StructureOutcome::MissingBinaryBinding => (
            Severity::Error,
            cold!("The evidence bundle is missing required binary binding fields (legacy v1 format without binary_sha256).").to_owned(),
        ),
        StructureOutcome::Valid { signer, .. }
            if pinned.is_some_and(|want| signer.as_bytes() != &want) =>
        {
            (
                Severity::Error,
                cold!("The evidence signer does not match --verify-key.").to_owned(),
            )
        }
        StructureOutcome::Valid {
            binary_sha256: recorded,
            ..
        } if recorded != expected_binary => (
            Severity::Error,
            say!(
                "The evidence binary SHA-256 {} does not match the expected binary SHA-256 {}.",
                recorded,
                expected_binary
            ),
        ),
        StructureOutcome::Valid { signer, .. } => {
            let signer_note = if pinned.is_some() {
                cold!("verified against --verify-key")
            } else {
                cold!("self-signed; pass --verify-key to verify signer identity")
            };
            let binary_note = if explicit_binary {
                cold!("binary_sha256 matched --expected-binary-sha256")
            } else {
                cold!("binary_sha256 matched running binary")
            };
            let signer_hex = signer.to_string();
            (
                Severity::Info,
                say!(
                    "The evidence bundle is intact ({}, {}). Ed25519 public key {}",
                    signer_note,
                    binary_note,
                    signer_hex.as_str()
                ),
            )
        }
    };
    if format == DiagnosticFormat::Human {
        note(&message);
        return Ok(i32::from(severity == Severity::Error));
    }
    let finding = Diagnostic::new("W_EVIDENCE", severity, message);
    Report {
        diagnostics: Some((vec![finding], SourceMap::new())),
        loss: None,
    }
    .write(format, super::FailOn::ERROR)
}

#[inline(never)]
fn temp_name(seed: &std::hash::RandomState, process: u32) -> String {
    use std::hash::BuildHasher;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNT: AtomicU64 = AtomicU64::new(0);
    let suffix = seed.hash_one((process, COUNT.fetch_add(1, Ordering::Relaxed)));
    format!(".weavon-evidence-{process}-{suffix:016x}.tmp")
}

#[cfg(unix)]
#[inline(never)]
fn publish(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use nix::errno::Errno;
    use nix::fcntl::{AtFlags, OFlag, open, openat};
    use nix::sys::stat::Mode;
    use nix::unistd::{UnlinkatFlags, linkat, unlinkat};
    use std::hash::RandomState;
    use std::io::Write;

    let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let parent = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let dir = open(
        parent,
        OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC,
        Mode::empty(),
    )?;
    let flags =
        OFlag::O_WRONLY | OFlag::O_CREAT | OFlag::O_EXCL | OFlag::O_CLOEXEC | OFlag::O_NOFOLLOW;
    let seed = RandomState::new();
    let process = std::process::id();
    let mut created = None;
    let mut last_error = io::Error::from(io::ErrorKind::AlreadyExists);
    for _ in 0..100 {
        let tmp = temp_name(&seed, process);
        match openat(&dir, tmp.as_str(), flags, Mode::from_bits_truncate(0o600)) {
            Ok(fd) => {
                created = Some((tmp, std::fs::File::from(fd)));
                break;
            }
            Err(Errno::EEXIST) => last_error = io::Error::from(io::ErrorKind::AlreadyExists),
            Err(error) => return Err(io::Error::from(error)),
        }
    }
    let (tmp, mut file) = created.ok_or(last_error)?;
    let result = file.write_all(bytes).and_then(|()| {
        linkat(&dir, tmp.as_str(), &dir, name, AtFlags::empty()).map_err(io::Error::from)
    });
    let _ = unlinkat(&dir, tmp.as_str(), UnlinkatFlags::NoRemoveDir);
    result
}

#[cfg(not(unix))]
#[cold]
#[inline(never)]
fn publish(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::hash::RandomState;
    use std::io::Write;

    let absolute = std::path::absolute(path)?;
    let path = absolute.as_path();
    let seed = RandomState::new();
    let process = std::process::id();
    let mut created = None;
    let mut last_error = io::Error::from(io::ErrorKind::AlreadyExists);
    for _ in 0..100 {
        let tmp = path.with_file_name(temp_name(&seed, process));
        match std::fs::File::create_new(&tmp) {
            Ok(file) => {
                created = Some((tmp, file));
                break;
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => last_error = error,
            Err(error) => return Err(error),
        }
    }
    let (tmp, mut file) = created.ok_or(last_error)?;
    let result = file
        .write_all(bytes)
        .and_then(|()| std::fs::hard_link(&tmp, path));
    drop(file);
    let _ = std::fs::remove_file(tmp);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use weavon_archive::zip::{Archive, ArchiveLimits};

    fn signed(name: &str, source: &[u8], body: &[u8], key: &SigningKey) -> Vec<u8> {
        let signature = key.sign_with_domain(DOMAIN, body);
        archive(name, source, body, key.public_key(), &signature).expect("an evidence ZIP")
    }

    fn empty_report() -> Report {
        Report {
            diagnostics: None,
            loss: None,
        }
    }

    const TEST_BINARY_SHA: &str =
        "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const OTHER_BINARY_SHA: &str =
        "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";

    #[test]
    fn check_evidence_rejects_a_change_at_every_byte_and_after_the_end() {
        let key = SigningKey::from_seed([7; 32]);
        let source = b"Hello.\r\n";
        let body = record("a.md", source, &empty_report(), &[], 0, TEST_BINARY_SHA);
        let mut bytes = signed("a.md", source, body.as_bytes(), &key);
        assert_eq!(
            verify_bytes(&bytes, TEST_BINARY_SHA),
            VerifyOutcome::Valid(key.public_key())
        );
        assert_eq!(
            verify_bytes(&bytes, OTHER_BINARY_SHA),
            VerifyOutcome::BinaryMismatch {
                recorded: TEST_BINARY_SHA.to_owned(),
                expected: OTHER_BINARY_SHA.to_owned(),
            }
        );
        for at in 0..bytes.len() {
            bytes[at] ^= 1;
            assert_eq!(
                verify_bytes(&bytes, TEST_BINARY_SHA),
                VerifyOutcome::Invalid,
                "accepted byte {at}"
            );
            bytes[at] ^= 1;
        }
        bytes.push(0);
        assert_eq!(
            verify_bytes(&bytes, TEST_BINARY_SHA),
            VerifyOutcome::Invalid
        );
    }

    #[test]
    fn check_evidence_requires_the_digest_name_and_signature_even_with_valid_zip_checksums() {
        let key = SigningKey::from_seed([8; 32]);
        let body = record("a.md", b"abc", &empty_report(), &[], 0, TEST_BINARY_SHA);
        let body = body.as_bytes();
        let valid = signed("a.md", b"abc", body, &key);
        assert_eq!(
            verify_bytes(&valid, TEST_BINARY_SHA),
            VerifyOutcome::Valid(key.public_key())
        );
        assert_eq!(
            verify_bytes(&signed("a.md", b"xyz", body, &key), TEST_BINARY_SHA),
            VerifyOutcome::Invalid
        );
        assert_eq!(
            verify_bytes(&signed("b.md", b"abc", body, &key), TEST_BINARY_SHA),
            VerifyOutcome::Invalid
        );
        assert_eq!(
            verify_bytes(&signed("a.md", b"abc", b"{}", &key), TEST_BINARY_SHA),
            VerifyOutcome::Invalid
        );
        let wrong = key.sign(body);
        let forged = archive("a.md", b"abc", body, key.public_key(), &wrong).expect("a ZIP");
        assert_eq!(
            verify_bytes(&forged, TEST_BINARY_SHA),
            VerifyOutcome::Invalid
        );
        for (written, name) in [
            ("xx/a.md", "../a.md"),
            ("xxxa.md", "..\\a.md"),
            ("C:a.md", "C:a.md"),
            ("a/b.md", "a/b.md"),
            ("a..md", "a..md"),
            ("NUL", "NUL"),
        ] {
            let body = record(name, b"abc", &empty_report(), &[], 0, TEST_BINARY_SHA);
            let signature = key.sign_with_domain(DOMAIN, body.as_bytes());
            let mut zip = archive(
                written,
                b"abc",
                body.as_bytes(),
                key.public_key(),
                &signature,
            )
            .expect("an evidence ZIP");
            let (written, name) = (format!("source/{written}"), format!("source/{name}"));
            let mut at = 0;
            while let Some(found) = zip[at..]
                .windows(written.len())
                .position(|window| window == written.as_bytes())
            {
                at += found;
                zip[at..at + name.len()].copy_from_slice(name.as_bytes());
                at += name.len();
            }
            let entries = Archive::open(&zip, ArchiveLimits::default()).expect("a ZIP");
            assert!(entries.contains(&name), "{name}");
            assert_eq!(
                verify_bytes(&zip, TEST_BINARY_SHA),
                VerifyOutcome::Invalid,
                "{name}"
            );
        }
    }

    #[test]
    fn check_evidence_requires_stored_entries_in_the_signed_order()
    -> std::result::Result<(), weavon_archive::zip::ArchiveError> {
        let key = SigningKey::from_seed([9; 32]);
        let source = vec![0; 2 << 20];
        let body = record("a.md", &source, &empty_report(), &[], 0, TEST_BINARY_SHA);
        let valid = signed("a.md", &source, body.as_bytes(), &key);
        let zip = Archive::open(&valid, ArchiveLimits::default())?;
        let seal = zip.raw_entry(2)?.data();
        for compressed in [false, true] {
            let mut changed = ArchiveWriter::new();
            if compressed {
                changed.write_deflated("source/a.md", &source)?;
            } else {
                changed.write_stored("source/a.md", &source)?;
                changed.write_stored("extra", b"")?;
            }
            changed.write_stored("record.json", body.as_bytes())?;
            changed.write_stored("signature.txt", seal)?;
            assert_eq!(
                verify_bytes(&changed.finish()?, TEST_BINARY_SHA),
                VerifyOutcome::Invalid
            );
        }
        Ok(())
    }

    #[test]
    fn publish_uses_random_temp_name_and_allows_parent_symlinks() {
        let dir = std::env::temp_dir().join(format!("weavon-pub-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        let predictable_pid_tmp = dir.join(format!(".weavon-evidence-{}", std::process::id()));
        std::fs::write(&predictable_pid_tmp, b"blocker").expect("blocker");
        let target = dir.join("out.zip");
        publish(&target, b"payload").expect("publish succeeds despite old PID temp file");
        assert_eq!(std::fs::read(&target).expect("read"), b"payload");
        assert_eq!(
            std::fs::read(&predictable_pid_tmp).expect("old untouched"),
            b"blocker"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn check_evidence_distinguishes_legacy_v1_missing_binding_and_mismatched_versions() {
        let key = SigningKey::from_seed([11; 32]);
        let source = b"Legacy note.\n";
        let sha = weavon::shared::sha256_hex(source);
        let legacy_record = format!(
            r#"{{"schema":"{SCHEMA}","version":1,"tool_version":"0.3.3","source":"a.md","sha256":"{sha}","timestamp":0,"checks":["injection"],"findings":[]}}"#
        );
        let legacy_zip = signed("a.md", source, legacy_record.as_bytes(), &key);
        assert_eq!(
            verify_bytes(&legacy_zip, TEST_BINARY_SHA),
            VerifyOutcome::MissingBinaryBinding
        );

        let full = record("a.md", source, &empty_report(), &[], 0, TEST_BINARY_SHA);
        let mismatched_version = full.replacen(
            &format!(r#""tool_version":"{}""#, weavon::WEAVON_VERSION),
            r#""tool_version":"0.0.0""#,
            1,
        );
        assert_ne!(mismatched_version, full);
        let mismatched_zip = signed("a.md", source, mismatched_version.as_bytes(), &key);
        assert_eq!(
            verify_bytes(&mismatched_zip, TEST_BINARY_SHA),
            VerifyOutcome::Invalid
        );
    }

    #[test]
    fn check_evidence_rejects_binary_bound_bundle_without_tool_version() {
        let key = SigningKey::from_seed([12; 32]);
        let source = b"Bound note.\n";
        let full = record("a.md", source, &empty_report(), &[], 0, TEST_BINARY_SHA);
        let without_tool_version = full.replacen(
            &format!(r#","tool_version":"{}""#, weavon::WEAVON_VERSION),
            "",
            1,
        );
        assert_ne!(without_tool_version, full);
        assert!(!without_tool_version.contains("tool_version"));
        let without_tool_zip = signed("a.md", source, without_tool_version.as_bytes(), &key);
        assert_eq!(
            verify_bytes(&without_tool_zip, TEST_BINARY_SHA),
            VerifyOutcome::Invalid
        );

        let sha = weavon::shared::sha256_hex(source);
        let legacy_without_tool = format!(
            r#"{{"schema":"{SCHEMA}","version":1,"source":"a.md","sha256":"{sha}","timestamp":0,"checks":["injection"],"findings":[]}}"#
        );
        let legacy_zip = signed("a.md", source, legacy_without_tool.as_bytes(), &key);
        assert_eq!(
            verify_bytes(&legacy_zip, TEST_BINARY_SHA),
            VerifyOutcome::MissingBinaryBinding
        );
    }
}
