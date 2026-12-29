//! SHA-256 (FIPS 180-4), HMAC-SHA256 (RFC 2104) and the digest types of a manifest.

use std::fmt;
use std::hint::black_box;
use std::str::FromStr;

use crate::ids::{BlockId, InvalidValue};
use crate::normalize::NormalizedText;

const BLOCK_LEN: usize = 64;

/// Streaming digest of the reviewed source.
#[derive(Clone, Default)]
pub struct Sha256(weavon_base::hash::Sha256);

impl Sha256 {
    /// Starts an empty digest.
    pub const fn new() -> Self {
        Self(weavon_base::hash::Sha256::new())
    }
    /// Adds bytes in source order.
    pub fn update(&mut self, data: &[u8]) {
        self.0.update(data);
    }
    /// Returns the digest.
    pub fn finalize(self) -> Sha256Digest {
        Sha256Digest(self.0.finalize().into_bytes())
    }
}

/// A streaming HMAC-SHA256 computation with a key of any length.
#[derive(Clone)]
pub struct HmacSha256 {
    inner: Sha256,
    outer: Sha256,
}

impl HmacSha256 {
    /// Starts a tag of no bytes under `key`.
    pub fn new(key: &[u8]) -> Self {
        let mut padded = [0u8; BLOCK_LEN];
        if key.len() > BLOCK_LEN {
            padded[..32].copy_from_slice(Sha256Digest::of(key).as_bytes());
        } else {
            padded[..key.len()].copy_from_slice(key);
        }
        let mut inner = Sha256::new();
        inner.update(&padded.map(|byte| byte ^ 0x36));
        let mut outer = Sha256::new();
        outer.update(&padded.map(|byte| byte ^ 0x5c));
        HmacSha256 { inner, outer }
    }

    /// Adds `data` to the message.
    pub fn update(&mut self, data: &[u8]) {
        self.inner.update(data);
    }

    /// Returns the tag bytes of the message.
    pub fn finalize(mut self) -> [u8; 32] {
        self.outer.update(self.inner.finalize().as_bytes());
        self.outer.finalize().0
    }
}

/// Compares two digests in a time that does not depend on their content.
///
/// ```
/// use weavon_review_manifest::constant_time_eq;
///
/// assert!(constant_time_eq(&[7; 32], &[7; 32]));
/// assert!(!constant_time_eq(&[7; 32], &[8; 32]));
/// ```
pub fn constant_time_eq(left: &[u8; 32], right: &[u8; 32]) -> bool {
    let difference = left
        .iter()
        .zip(right)
        .fold(0u8, |seen, (a, b)| black_box(seen | (a ^ b)));
    black_box(difference) == 0
}

/// A SHA-256 digest. It prints as 64 lowercase hexadecimal digits.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Sha256Digest([u8; 32]);

impl Sha256Digest {
    /// Returns the digest with the bytes `bytes`.
    pub const fn from_bytes(bytes: [u8; 32]) -> Self {
        Sha256Digest(bytes)
    }

    /// Returns the SHA-256 digest of `data`.
    pub fn of(data: &[u8]) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(data);
        hasher.finalize()
    }

    /// Returns the bytes.
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl fmt::Display for Sha256Digest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_hex(&self.0, f)
    }
}

impl fmt::Debug for Sha256Digest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Sha256Digest({self})")
    }
}

impl FromStr for Sha256Digest {
    type Err = InvalidValue;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        parse_hex(text).map(Sha256Digest)
    }
}

/// The keyed tag of one exported block.
///
/// Only [`ReviewKey::tag`] and the manifest parsers make a tag. A raw
/// [`Sha256Digest`] has a different type, so it cannot enter an embedded
/// manifest. The comparison of two tags takes constant time.
#[derive(Clone, Copy)]
pub struct HmacTag([u8; 32]);

impl HmacTag {
    pub(crate) fn parse(text: &str) -> Result<Self, InvalidValue> {
        parse_hex(text).map(HmacTag)
    }
}

impl PartialEq for HmacTag {
    fn eq(&self, other: &Self) -> bool {
        constant_time_eq(&self.0, &other.0)
    }
}

impl Eq for HmacTag {}

impl fmt::Display for HmacTag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_hex(&self.0, f)
    }
}

impl fmt::Debug for HmacTag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "HmacTag({self})")
    }
}

/// The secret 256-bit key of one send.
///
/// The key stays on the machine of the author, at [`HmacKeyRef`]. `Debug`
/// does not print it.
///
/// [`HmacKeyRef`]: crate::HmacKeyRef
#[derive(Clone)]
pub struct ReviewKey([u8; 32]);

impl ReviewKey {
    /// Returns the key with the bytes `bytes`.
    ///
    /// The bytes must come from the random generator of the operating
    /// system, and each send needs new ones.
    ///
    /// # Errors
    ///
    /// Returns an error when all bytes are equal, which is the content of a
    /// buffer that no generator filled.
    pub fn from_random_bytes(bytes: [u8; 32]) -> Result<Self, InvalidValue> {
        if bytes.iter().all(|byte| *byte == bytes[0]) {
            return Err(InvalidValue::new("32 random bytes"));
        }
        Ok(ReviewKey(bytes))
    }

    /// Reads the text of a key file.
    ///
    /// # Errors
    ///
    /// Returns an error when the text is not the output of
    /// [`ReviewKey::to_key_file`].
    pub fn from_key_file(text: &str) -> Result<Self, InvalidValue> {
        parse_hex(text.trim_ascii_end()).and_then(Self::from_random_bytes)
    }

    /// Returns the text of the key file: 64 hexadecimal digits and a newline.
    pub fn to_key_file(&self) -> String {
        format!("{}\n", Sha256Digest(self.0))
    }

    /// Returns the tag of a block.
    ///
    /// HMAC-SHA256 uses the per-send key. The message is the UTF-8 bytes of
    /// the block identifier, one NUL byte (0x00), then the UTF-8 bytes of the
    /// normalized text. The identifier separates tags for identical blocks.
    pub fn tag(&self, block_id: &BlockId, text: &NormalizedText) -> HmacTag {
        let mut hmac = HmacSha256::new(&self.0);
        hmac.update(block_id.as_str().as_bytes());
        hmac.update(&[0]);
        hmac.update(text.as_str().as_bytes());
        HmacTag(hmac.finalize())
    }
}

impl fmt::Debug for ReviewKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ReviewKey(..)")
    }
}

fn write_hex(bytes: &[u8; 32], f: &mut fmt::Formatter<'_>) -> fmt::Result {
    bytes.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
}

fn parse_hex(text: &str) -> Result<[u8; 32], InvalidValue> {
    let invalid = InvalidValue::new("64 lowercase hexadecimal digits");
    if text.len() != 64 {
        return Err(invalid);
    }
    let mut bytes = [0u8; 32];
    for (byte, [high, low]) in bytes.iter_mut().zip(text.as_bytes().as_chunks::<2>().0) {
        match (hex_digit(*high), hex_digit(*low)) {
            (Some(high), Some(low)) => *byte = high << 4 | low,
            _ => return Err(invalid),
        }
    }
    Ok(bytes)
}

fn hex_digit(digit: u8) -> Option<u8> {
    match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        _ => None,
    }
}
