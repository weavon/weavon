//! The standard security handler of encrypted PDF files (ISO 32000-1,
//! 7.6.3, and ISO 32000-2, 7.6.4). Revisions 2 to 4 use RC4 with keys of 40
//! to 128 bits, revision 4 also uses AES-128, and revisions 5 and 6 use
//! AES-256.

mod crypto;

use std::fmt;
use std::rc::Rc;

use weavon_core::pack::{sha384, sha512};
use weavon_core::shared::{md5_parts, nfc, sha256, sha256_parts};
use weavon_core::{Context, Password};

use self::crypto::{Aes, rc4};
use super::parser::{Dict, Object, Stream, parse_error};
use crate::{BoxError, PdfResult as Result};

/// The padding of a password of revisions 2 to 4 (ISO 32000-1, 7.6.3.3,
/// Algorithm 2).
const PADDING: [u8; 32] = [
    0x28, 0xbf, 0x4e, 0x5e, 0x4e, 0x75, 0x8a, 0x41, 0x64, 0x00, 0x4e, 0x56, 0xff, 0xfa, 0x01, 0x08,
    0x2e, 0x2e, 0x00, 0xb6, 0xd0, 0x68, 0x3e, 0x80, 0x2f, 0x0c, 0xa9, 0xfe, 0x64, 0x53, 0x69, 0x7a,
];

/// The cipher of a crypt filter, from its `/CFM` value (ISO 32000-2, 7.6.6).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Method {
    Identity,
    Rc4,
    Aes,
}

/// Revisions 2 to 4 make a key for each object from the file key with MD5.
/// Revisions 5 and 6 use the file key for each object.
enum FileKey {
    Md5(Vec<u8>),
    Sha([u8; 32]),
}

/// The cipher and the key of the strings or the stream data of one object.
#[derive(Clone, PartialEq)]
pub(crate) struct Cipher {
    aes: bool,
    key: Vec<u8>,
}

impl fmt::Debug for Cipher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Cipher(..)")
    }
}

impl Cipher {
    /// Returns `None` for AES data with a length or a padding that is not
    /// valid.
    pub(crate) fn decrypt(&self, data: &[u8]) -> Option<Vec<u8>> {
        if !self.aes {
            return Some(rc4(&self.key, data));
        }
        if data.is_empty() {
            return Some(Vec::new());
        }
        let (iv, body) = data.split_first_chunk::<16>()?;
        let (blocks, []) = body.as_chunks::<16>() else {
            return None;
        };
        let mut plain = Aes::new(&self.key)?.cbc_decrypt(*iv, blocks);
        let pad = *plain.last()?;
        let kept = plain.len().checked_sub(usize::from(pad))?;
        if !(1..=16).contains(&pad) || plain[kept..].iter().any(|&byte| byte != pad) {
            return None;
        }
        plain.truncate(kept);
        Some(plain)
    }
}

pub(crate) struct Decryptor {
    key: FileKey,
    strings: Method,
    streams: Method,
    embedded_files: Method,
    crypt_filters: Rc<Dict>,
    encrypt_metadata: bool,
    encrypt_object: Option<u32>,
}

#[cold]
#[inline(never)]
fn unsupported(what: &str, value: &dyn fmt::Display) -> BoxError {
    parse_error(format!(
        "the file uses {what}{value}, which the reader does not support"
    ))
}

#[cold]
#[inline(never)]
fn not_valid() -> BoxError {
    parse_error("the encryption dictionary of the file is not valid")
}

#[cold]
#[inline(never)]
fn object_error(id: u32, what: &str) -> BoxError {
    parse_error(format!("object {id} has {what}"))
}

/// Returns the cipher of the crypt filter `name` of `/CF`.
fn method(crypt_filters: &Dict, name: &str) -> Result<Method> {
    if name == "Identity" {
        return Ok(Method::Identity);
    }
    let filter = crypt_filters
        .get(name)
        .and_then(Object::as_dict)
        .ok_or_else(not_valid)?;
    match filter
        .get("CFM")
        .and_then(Object::as_name)
        .unwrap_or("None")
    {
        "None" => Ok(Method::Identity),
        "V2" => Ok(Method::Rc4),
        "AESV2" | "AESV3" => Ok(Method::Aes),
        other => Err(unsupported("the crypt filter method /", &other)),
    }
}

/// Returns the `/Name` of the `/Crypt` filter of a stream, which is first
/// in its filter list (ISO 32000-2, 7.4.10).
fn crypt_filter(dict: &Dict) -> Option<&str> {
    let first = |key| match dict.get(key) {
        Some(Object::Array(items)) => items.first(),
        other => other,
    };
    if first("Filter")?.as_name()? != "Crypt" {
        return None;
    }
    Some(
        first("DecodeParms")
            .and_then(Object::as_dict)
            .and_then(|parms| parms.get("Name"))
            .and_then(Object::as_name)
            .unwrap_or("Identity"),
    )
}

impl Decryptor {
    /// Checks `password` as the user password and as the owner password.
    /// `file_id` is the first string of the trailer `/ID`. The error never
    /// contains the password.
    pub(crate) fn new(
        dict: &Dict,
        file_id: &[u8],
        encrypt_object: Option<u32>,
        password: &Password,
        context: &Context,
    ) -> Result<Self> {
        let int = |key| dict.get(key).and_then(Object::as_i64);
        let string = |key| dict.get(key).and_then(Object::as_bytes).unwrap_or_default();
        let handler = dict.get("Filter").and_then(Object::as_name);
        if handler != Some("Standard") {
            return Err(unsupported(
                "the security handler /",
                &handler.unwrap_or_default(),
            ));
        }
        let version = int("V").unwrap_or(0);
        let encrypt_metadata = !matches!(dict.get("EncryptMetadata"), Some(Object::Bool(false)));
        let crypt_filters = dict
            .get("CF")
            .and_then(Object::shared_dict)
            .cloned()
            .unwrap_or_default();
        let (strings, streams, embedded_files) = match version {
            1 | 2 => (Method::Rc4, Method::Rc4, Method::Rc4),
            4 | 5 => {
                let named = |key, default| match dict.get(key).and_then(Object::as_name) {
                    Some(name) => method(&crypt_filters, name),
                    None => Ok(default),
                };
                let streams = named("StmF", Method::Identity)?;
                (
                    named("StrF", Method::Identity)?,
                    streams,
                    named("EFF", streams)?,
                )
            }
            _ => return Err(unsupported("/V ", &version)),
        };
        let given = password.as_bytes();
        let (owner, user) = (string("O"), string("U"));
        let revision = int("R").unwrap_or(0);
        let key = match revision {
            2..=4 => {
                let key_length = match (version, int("Length")) {
                    (1, _) | (2, None) => 5,
                    (4, None) => 16,
                    (_, Some(bits)) if (40..=128).contains(&bits) && bits % 8 == 0 => {
                        bits as usize / 8
                    }
                    (_, bits) => return Err(unsupported("the key /Length ", &bits.unwrap_or(0))),
                };
                let (Some(owner), Some(user), Some(permissions)) =
                    (owner.first_chunk(), user.first_chunk(), int("P"))
                else {
                    return Err(not_valid());
                };
                let check = Md5Check {
                    revision,
                    key_length,
                    owner,
                    user,
                    permissions: (permissions as i32).to_le_bytes(),
                    file_id,
                    encrypt_metadata,
                };
                let other = latin1_password(given).filter(|other| other.as_bytes() != given);
                check
                    .key(given)
                    .or_else(|| check.key(other?.as_bytes()))
                    .map(FileKey::Md5)
            }
            5 | 6 => {
                let (Some(owner), Some(user), Some(owner_key), Some(user_key), Some(perms)) = (
                    owner.first_chunk(),
                    user.first_chunk(),
                    string("OE").first_chunk(),
                    string("UE").first_chunk(),
                    string("Perms").first_chunk::<16>(),
                ) else {
                    return Err(not_valid());
                };
                let check = ShaCheck {
                    revision,
                    owner,
                    user,
                    owner_key,
                    user_key,
                    context,
                };
                let mut key = check.key(given)?;
                let other = utf8_password(given).filter(|other| other.as_bytes() != given);
                if let (None, Some(other)) = (key, other) {
                    key = check.key(other.as_bytes())?;
                }
                if let Some(key) = &key {
                    let mut perms = *perms;
                    Aes::new(key).ok_or_else(not_valid)?.decrypt(&mut perms);
                    let permissions = int("P").map(|p| (p as i32).to_le_bytes());
                    if perms[9..12] != *b"adb" || permissions != perms.first_chunk().copied() {
                        return Err(not_valid());
                    }
                }
                key.map(FileKey::Sha)
            }
            _ => return Err(unsupported("/R ", &revision)),
        };
        let Some(key) = key else {
            return Err(parse_error(if given.is_empty() {
                "the file is encrypted and needs a password"
            } else {
                "the password does not open the encrypted file"
            }));
        };
        Ok(Self {
            key,
            strings,
            streams,
            embedded_files,
            crypt_filters,
            encrypt_metadata,
            encrypt_object,
        })
    }

    /// Decrypts the strings of indirect object `id`, and gives its stream
    /// the cipher of its data. The encryption dictionary, a cross-reference
    /// stream and a metadata stream that the file does not encrypt stay as
    /// they are.
    pub(crate) fn object(&self, object: Object, id: u32, generation: u16) -> Result<Object> {
        if Some(id) == self.encrypt_object {
            return Ok(object);
        }
        let mut stream_method = Method::Identity;
        if let Object::Stream(stream) = &object {
            let kind = stream.dict.get("Type").and_then(Object::as_name);
            stream_method = match (kind, crypt_filter(&stream.dict)) {
                (Some("XRef"), _) => return Ok(object),
                (Some("Metadata"), _) if !self.encrypt_metadata => return Ok(object),
                (_, Some(name)) => method(&self.crypt_filters, name)?,
                (Some("EmbeddedFile"), None) => self.embedded_files,
                _ => self.streams,
            };
        }
        let object = match self.cipher(self.strings, id, generation) {
            Some(cipher) => decrypt_strings(object, &cipher, id)?,
            None => object,
        };
        Ok(match (object, self.cipher(stream_method, id, generation)) {
            (Object::Stream(stream), Some(cipher)) => Object::Stream(Rc::new(Stream {
                dict: stream.dict.clone(),
                data: stream.data.clone(),
                crypt: Some(cipher),
            })),
            (object, _) => object,
        })
    }

    /// Returns the cipher of the data of object `id` (ISO 32000-1, 7.6.2,
    /// Algorithm 1, and ISO 32000-2, 7.6.3.3, Algorithm 1.A).
    fn cipher(&self, method: Method, id: u32, generation: u16) -> Option<Cipher> {
        let aes = match method {
            Method::Identity => return None,
            Method::Rc4 => false,
            Method::Aes => true,
        };
        let key = match &self.key {
            FileKey::Sha(key) => key.to_vec(),
            FileKey::Md5(key) => {
                let salt: &[u8] = if aes { b"sAlT" } else { b"" };
                let id = &id.to_le_bytes()[..3];
                let hash = md5_parts(&[key, id, &generation.to_le_bytes(), salt]);
                hash[..(key.len() + 5).min(16)].to_vec()
            }
        };
        Some(Cipher { aes, key })
    }
}

fn decrypt_strings(object: Object, cipher: &Cipher, id: u32) -> Result<Object> {
    Ok(match object {
        Object::Str(bytes) => Object::Str(
            cipher
                .decrypt(&bytes)
                .ok_or_else(|| object_error(id, "an encrypted string that is not valid"))?
                .into(),
        ),
        Object::Array(items) => Object::Array(
            items
                .iter()
                .map(|item| decrypt_strings(item.clone(), cipher, id))
                .collect::<Result<_>>()?,
        ),
        Object::Dict(dict) => Object::Dict(Rc::new(dict_strings(&dict, cipher, id)?)),
        Object::Stream(stream) => Object::Stream(Rc::new(Stream {
            dict: Rc::new(dict_strings(&stream.dict, cipher, id)?),
            data: stream.data.clone(),
            crypt: None,
        })),
        other => other,
    })
}

fn dict_strings(dict: &Dict, cipher: &Cipher, id: u32) -> Result<Dict> {
    let mut out = Dict::new();
    for (key, value) in dict {
        out.insert(key.clone(), decrypt_strings(value.clone(), cipher, id)?);
    }
    Ok(out)
}

/// The values of the dictionary of revisions 2 to 4.
struct Md5Check<'a> {
    revision: i64,
    key_length: usize,
    owner: &'a [u8; 32],
    user: &'a [u8; 32],
    permissions: [u8; 4],
    file_id: &'a [u8],
    encrypt_metadata: bool,
}

fn pad(password: &[u8]) -> [u8; 32] {
    let take = password.len().min(32);
    let mut padded = [0u8; 32];
    let (head, tail) = padded.split_at_mut(take);
    head.copy_from_slice(&password[..take]);
    tail.copy_from_slice(&PADDING[..32 - take]);
    padded
}

fn xor(key: &[u8], round: u8) -> Vec<u8> {
    key.iter().map(|byte| byte ^ round).collect()
}

impl Md5Check<'_> {
    /// Returns the RC4 rounds of revision 2 or of the later revisions.
    fn rounds(&self) -> u8 {
        if self.revision == 2 { 1 } else { 20 }
    }

    /// Returns `hash` after the 50 extra MD5 rounds of revisions 3 and 4,
    /// each over the first `take` bytes of the last hash.
    fn more_md5(&self, mut hash: [u8; 16], take: usize) -> [u8; 16] {
        if self.revision >= 3 {
            for _ in 0..50 {
                hash = md5_parts(&[&hash[..take]]);
            }
        }
        hash
    }

    fn key(&self, password: &[u8]) -> Option<Vec<u8>> {
        self.user_key(&pad(password)).or_else(|| {
            // ISO 32000-1, 7.6.3.4, Algorithms 3 and 7. The owner password
            // decrypts `/O` to the padded user password.
            let hash = self.more_md5(md5_parts(&[&pad(password)]), 16);
            let key = &hash[..self.key_length];
            let mut user = self.owner.to_vec();
            for round in (0..self.rounds()).rev() {
                user = rc4(&xor(key, round), &user);
            }
            self.user_key(user.first_chunk()?)
        })
    }

    /// Returns the file key of the padded user password `padded` when it
    /// gives `/U` (ISO 32000-1, 7.6.3.3, Algorithm 2, and 7.6.3.4,
    /// Algorithms 4 to 6).
    fn user_key(&self, padded: &[u8; 32]) -> Option<Vec<u8>> {
        let metadata: &[u8] = if self.revision >= 4 && !self.encrypt_metadata {
            &[0xff; 4]
        } else {
            &[]
        };
        let parts: [&[u8]; 5] = [
            padded,
            self.owner,
            &self.permissions,
            self.file_id,
            metadata,
        ];
        let hash = self.more_md5(md5_parts(&parts), self.key_length);
        let key = hash[..self.key_length].to_vec();
        let (mut check, compared) = if self.revision == 2 {
            (PADDING.to_vec(), 32)
        } else {
            (md5_parts(&[&PADDING, self.file_id]).to_vec(), 16)
        };
        for round in 0..self.rounds() {
            check = rc4(&xor(&key, round), &check);
        }
        (check[..compared] == self.user[..compared]).then_some(key)
    }
}

/// The values of the dictionary of revisions 5 and 6.
struct ShaCheck<'a> {
    revision: i64,
    owner: &'a [u8; 48],
    user: &'a [u8; 48],
    owner_key: &'a [u8; 32],
    user_key: &'a [u8; 32],
    context: &'a Context,
}

impl ShaCheck<'_> {
    /// Returns the file key when `password` is the owner password or the
    /// user password (ISO 32000-2, 7.6.4.3.3, Algorithm 2.A).
    fn key(&self, password: &[u8]) -> Result<Option<[u8; 32]>> {
        let password = &password[..password.len().min(127)];
        let (owner, user) = (&self.owner[..], &self.user[..]);
        let (salt, data, encrypted) = if self.hash(password, &owner[32..40], user)? == owner[..32] {
            (&owner[40..], user, self.owner_key)
        } else if self.hash(password, &user[32..40], &[])? == user[..32] {
            (&user[40..], &[][..], self.user_key)
        } else {
            return Ok(None);
        };
        let aes = Aes::new(&self.hash(password, salt, data)?).ok_or_else(not_valid)?;
        let key = aes.cbc_decrypt([0; 16], encrypted.as_chunks().0);
        Ok(key.first_chunk().copied())
    }

    /// Revision 5 uses SHA-256, and revision 6 uses ISO 32000-2, 7.6.4.3.4,
    /// Algorithm 2.B.
    fn hash(&self, password: &[u8], salt: &[u8], data: &[u8]) -> Result<[u8; 32]> {
        let mut hash = sha256_parts(&[password, salt, data]).to_vec();
        if self.revision == 6 {
            let mut rounds = 0;
            loop {
                self.context.check_deadline()?;
                let (Some(aes), Some(iv)) = (Aes::new(&hash[..16]), hash[16..].first_chunk())
                else {
                    return Err(not_valid());
                };
                let input = [password, &hash, data].concat().repeat(64);
                let encrypted = aes.cbc_encrypt(*iv, input.as_chunks().0);
                hash = match encrypted[..16].iter().map(|&b| u32::from(b)).sum::<u32>() % 3 {
                    0 => sha256(&encrypted).to_vec(),
                    1 => sha384(&encrypted).to_vec(),
                    _ => sha512(&encrypted).to_vec(),
                };
                rounds += 1;
                let last = encrypted.last().map_or(0, |&byte| usize::from(byte));
                if rounds >= 64 && last + 32 <= rounds {
                    break;
                }
            }
        }
        hash.first_chunk().copied().ok_or_else(not_valid)
    }
}

/// Returns a UTF-8 password as Latin-1 bytes when each character is in
/// Latin-1. Revisions 2 to 4 take PDFDocEncoding, which is the same as
/// Latin-1 for the printable characters from U+00A1.
fn latin1_password(given: &[u8]) -> Option<Password> {
    std::str::from_utf8(given)
        .ok()?
        .chars()
        .map(|c| u8::try_from(c).ok())
        .collect::<Option<Vec<u8>>>()
        .map(Password::new)
}

/// Returns a UTF-8 password with the mapping of SASLprep (RFC 4013, 2.1)
/// and NFC, for revisions 5 and 6. SASLprep uses NFKC, which differs from
/// NFC only for compatibility characters.
fn utf8_password(given: &[u8]) -> Option<Password> {
    let mapped: String = std::str::from_utf8(given)
        .ok()?
        .chars()
        .filter_map(|c| match c {
            '\u{ad}'
            | '\u{34f}'
            | '\u{1806}'
            | '\u{180b}'..='\u{180d}'
            | '\u{200b}'..='\u{200d}'
            | '\u{2060}'
            | '\u{fe00}'..='\u{fe0f}'
            | '\u{feff}' => None,
            '\u{a0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200a}'
            | '\u{202f}'
            | '\u{205f}'
            | '\u{3000}' => Some(' '),
            c => Some(c),
        })
        .collect();
    Some(Password::new(nfc(&mapped).into_owned()))
}

#[cfg(test)]
mod tests {
    use weavon_core::{CancelToken, Context, Error, Password};

    use super::ShaCheck;
    use crate::reader::document::Document;
    use crate::reader::parser::Object;

    #[test]
    fn a_cancelled_context_stops_the_revision_6_hash() {
        let mut context = Context::pure();
        let token = CancelToken::new();
        token.cancel();
        context.set_cancel_token(Some(token));
        let check = ShaCheck {
            revision: 6,
            owner: &[0; 48],
            user: &[0; 48],
            owner_key: &[0; 32],
            user_key: &[0; 32],
            context: &context,
        };
        let result = check.hash(b"password", &[0; 8], &[]);
        assert!(matches!(
            result.map_err(|error| *error.0),
            Err(Error::Cancelled)
        ));
    }

    #[test]
    fn metadata_stays_clear_when_encrypt_metadata_is_false() {
        let bytes = include_bytes!("../../tests/fixtures/encrypted/aes-128.pdf");
        let context = Context::pure();
        let password = Password::new("aes128");
        let mut document = Document::open(bytes, &context, &password).expect("open");
        let catalog = document.catalog().expect("catalog");
        let Ok(Object::Stream(stream)) = document.lookup(&catalog, "Metadata") else {
            panic!("the file has no metadata stream");
        };
        let xml = document.decode_strict(&stream).expect("decode");
        let xml = String::from_utf8_lossy(&xml);
        assert!(xml.contains("<dc:title>Clear metadata</dc:title>"), "{xml}");
    }
}
