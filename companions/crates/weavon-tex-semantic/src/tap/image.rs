use crate::{Digest32, Error, Fuel, Result, Sha256, charge, path};

/// The pinned image of one figure. The host stores the bytes at `path`, next to
/// the HTML file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub path: String,
    pub digest: Digest32,
    pub byte_size: u64,
    pub media_type: &'static str,
}

impl Image {
    pub(super) fn pin(id: u64, name: &str, bytes: &[u8], f: &mut Fuel) -> Result<Self> {
        path(name)?;
        charge(f, 1, 1024)?;
        f.step(bytes.len())?;
        Ok(Self {
            path: name.to_owned(),
            digest: Sha256::digest(bytes),
            byte_size: bytes.len() as u64,
            media_type: media_type(bytes).ok_or(Error::ImageFormat(id))?,
        })
    }

    /// The path as a relative URL.
    pub(crate) fn url(&self) -> String {
        let mut out = String::new();
        for b in self.path.bytes() {
            if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
                out.push(char::from(b));
            } else {
                out.push_str(&format!("%{b:02X}"));
            }
        }
        out
    }
}

fn media_type(bytes: &[u8]) -> Option<&'static str> {
    let brand = |at: usize, tag: &[u8]| bytes.get(at..at + tag.len()) == Some(tag);
    if brand(0, b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if brand(0, b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if brand(0, b"GIF87a") || brand(0, b"GIF89a") {
        Some("image/gif")
    } else if brand(0, b"RIFF") && brand(8, b"WEBP") {
        Some("image/webp")
    } else if brand(4, b"ftypavif") || brand(4, b"ftypavis") {
        Some("image/avif")
    } else {
        std::str::from_utf8(bytes)
            .is_ok_and(is_svg)
            .then_some("image/svg+xml")
    }
}

fn is_svg(text: &str) -> bool {
    let mut rest = text.trim_start_matches('\u{feff}').trim_start();
    while rest.starts_with("<?") || rest.starts_with("<!") {
        let after = if rest.starts_with("<!--") {
            rest.split_once("-->")
        } else if rest
            .split_once('>')
            .is_some_and(|(head, _)| head.contains('['))
        {
            rest.split_once(']').and_then(|(_, s)| s.split_once('>'))
        } else {
            rest.split_once('>')
        };
        let Some((_, after)) = after else {
            return false;
        };
        rest = after.trim_start();
    }
    rest.strip_prefix("<svg")
        .is_some_and(|s| s.starts_with(|c: char| c.is_ascii_whitespace() || c == '>'))
}
