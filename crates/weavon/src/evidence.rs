//! The signed evidence bundle shared by the command line and MCP.
use crate::ast::json::JsonTape;
use crate::pack::{PublicKey, Signature};
use weavon_archive::media::{base64_decode, base64_encode};
use weavon_archive::zip::ArchiveWriter;

/// Signature domain of evidence records.
pub const DOMAIN: &[u8] = b"weavon.check.evidence.v1\0";
/// Name of the signed record schema.
pub const SCHEMA: &str = "weavon.check.evidence";
/// Largest source in bytes.
pub const MAX_SOURCE: usize = 64 << 20;
/// Largest signed record in bytes.
pub const MAX_RECORD: usize = 8 << 20;
/// Largest accepted archive in bytes.
pub const MAX_BUNDLE: usize = MAX_SOURCE + MAX_RECORD + 1024;
/// JSON value limit for a record.
pub const MAX_VALUES: usize = 1 << 20;

/// Whether a source name fits one safe archive component.
pub fn safe_name(name: &str) -> bool {
    name.len() <= 255 && !name.contains("..") && crate::is_safe_media_segment(name)
}

/// Encodes the three entries in the order covered by verification.
pub fn archive(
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

/// Returns the signing key only for an intact, correctly signed bundle.
pub fn verify_bytes(bytes: &[u8]) -> Option<PublicKey> {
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
    root.lookup("timestamp")?.as_i64()?;
    root.lookup("findings")?.as_array()?;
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
    if let Some(tool) = tool {
        tool.as_str()?;
    }
    let optional = [audit, checks, tool].iter().filter(|v| v.is_some()).count();
    (root.len() == 6 + optional
        && root.lookup("schema")?.as_str()? == SCHEMA
        && root.lookup("version")?.as_u64()? == 1
        && root.lookup("source")?.as_str()? == name
        && root.lookup("sha256")?.as_str()? == crate::shared::sha256_hex(source))
    .then_some(key)
}
