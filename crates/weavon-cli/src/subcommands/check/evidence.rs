use std::path::Path;

use weavon::Result;
use weavon::ast::json::JsonTape;
use weavon::pack::{PublicKey, Signature};
use weavon_archive::media::{base64_decode, base64_encode};
use weavon_archive::zip::ArchiveWriter;

use super::super::document::note;

const DOMAIN: &[u8] = b"weavon.check.evidence.v1\0";
const SCHEMA: &str = "weavon.check.evidence";
const MAX_SOURCE: usize = 64 << 20;
const MAX_RECORD: usize = 8 << 20;
const MAX_BUNDLE: usize = MAX_SOURCE + MAX_RECORD + 1024;
const MAX_VALUES: usize = 1 << 20;

fn safe_name(name: &str) -> bool {
    name.len() <= 255 && !name.contains("..") && weavon::is_safe_media_segment(name)
}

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
    zip.write_stored(&format!("source/{name}"), source).ok()?;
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

fn verify_bytes(bytes: &[u8]) -> Option<PublicKey> {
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
    (root.len() == 6 + usize::from(audit.is_some())
        && root.lookup("schema")?.as_str()? == SCHEMA
        && root.lookup("version")?.as_u64()? == 1
        && root.lookup("source")?.as_str()? == name
        && root.lookup("sha256")?.as_str()? == weavon::shared::sha256_hex(source))
    .then_some(key)
}

pub(super) fn verify(path: &str) -> Result<i32> {
    let bytes = weavon::read_regular_nofollow_file(Path::new(path), Some(MAX_BUNDLE))
        .map_err(|e| weavon::error::io_error(path, "readFile", &e))?;
    let Some(signer) = verify_bytes(&bytes) else {
        note("The evidence bundle is invalid or has changed.");
        return Ok(1);
    };
    note(&format!(
        "The evidence bundle is intact. Ed25519 public key {signer}"
    ));
    Ok(0)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, reason = "a broken fixture stops the test")]
    use super::*;
    use weavon::ast::json::JsonWriter;
    use weavon::pack::SigningKey;
    use weavon_archive::zip::{Archive, ArchiveLimits};

    fn record(name: &str, source: &[u8]) -> String {
        let mut json = JsonWriter::new();
        json.object(|out| {
            out.field_str("schema", "weavon.check.evidence")
                .field_u64("version", 1)
                .field_str("source", name)
                .field_str("sha256", &weavon::shared::sha256_hex(source))
                .field_i64("timestamp", 0)
                .field_raw("findings", "[]");
        });
        json.into_string()
    }

    fn signed(name: &str, source: &[u8], body: &[u8], key: &SigningKey) -> Vec<u8> {
        let signature = key.sign_with_domain(DOMAIN, body);
        archive(name, source, body, key.public_key(), &signature).expect("an evidence ZIP")
    }

    #[test]
    fn check_evidence_rejects_a_change_at_every_byte_and_after_the_end() {
        let key = SigningKey::from_seed([7; 32]);
        let source = b"Hello.\r\n";
        let body = record("a.md", source);
        let mut bytes = signed("a.md", source, body.as_bytes(), &key);
        assert_eq!(verify_bytes(&bytes), Some(key.public_key()));
        for at in 0..bytes.len() {
            bytes[at] ^= 1;
            assert!(verify_bytes(&bytes).is_none(), "accepted byte {at}");
            bytes[at] ^= 1;
        }
        bytes.push(0);
        assert!(verify_bytes(&bytes).is_none());
    }

    #[test]
    fn check_evidence_requires_the_digest_name_and_signature_even_with_valid_zip_checksums() {
        let key = SigningKey::from_seed([8; 32]);
        let body = record("a.md", b"abc");
        let body = body.as_bytes();
        let valid = signed("a.md", b"abc", body, &key);
        assert_eq!(verify_bytes(&valid), Some(key.public_key()));
        assert!(verify_bytes(&signed("a.md", b"xyz", body, &key)).is_none());
        assert!(verify_bytes(&signed("b.md", b"abc", body, &key)).is_none());
        assert!(verify_bytes(&signed("a.md", b"abc", b"{}", &key)).is_none());
        let wrong = key.sign(body);
        let forged = archive("a.md", b"abc", body, key.public_key(), &wrong).expect("a ZIP");
        assert!(verify_bytes(&forged).is_none());
        for name in ["../a.md", "..\\a.md", "C:a.md", "a/b.md", "a..md", "NUL"] {
            let body = record(name, b"abc");
            assert!(verify_bytes(&signed(name, b"abc", body.as_bytes(), &key)).is_none());
        }
    }

    #[test]
    fn check_evidence_requires_stored_entries_in_the_signed_order()
    -> std::result::Result<(), weavon_archive::zip::ArchiveError> {
        let key = SigningKey::from_seed([9; 32]);
        let source = vec![0; 2 << 20];
        let body = record("a.md", &source);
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
            assert!(verify_bytes(&changed.finish()?).is_none());
        }
        Ok(())
    }
}
