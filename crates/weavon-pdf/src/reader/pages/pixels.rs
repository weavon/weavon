use std::collections::BTreeMap;

use weavon_core::Result;
use weavon_core::shared::Sha256Hasher;
use weavon_pages::{Color, Page, PageImage, PageItem};
use weavon_vector::Rgba8;

use super::super::parser::{Object, Stream};
use super::PdfPages;
use crate::{PdfResult, pdf_err};

/// Content digests keyed by PDF image resource identifier.
pub type ImageDigests = BTreeMap<String, [u8; 32]>;

impl PdfPages<'_> {
    /// Decode an image object from a page of this PDF for a preview.
    /// Returns no pixels for an unsupported encoding.
    ///
    /// # Errors
    ///
    /// Returns an error if the image exceeds the byte budget or the reader
    /// cannot resolve the stream.
    pub fn image_pixels(&mut self, image: &PageImage, max_bytes: usize) -> Result<Option<Rgba8>> {
        Ok(self.pixels(image, max_bytes)?)
    }

    /// Computes a SHA-256 content digest of an image on a page of this PDF.
    ///
    /// Decodes supported images to RGBA pixels and hashes the pixel buffer.
    /// For other XObject streams within `max_bytes`, hashes the stream bytes
    /// together with the color space, bit depth, decode parameters, and masks.
    /// Returns `Ok(None)` when the image content cannot be read within budget.
    ///
    /// # Errors
    ///
    /// Returns an error only on an unrecoverable PDF read fault.
    pub fn image_digest(
        &mut self,
        image: &PageImage,
        max_bytes: usize,
    ) -> Result<Option<[u8; 32]>> {
        Ok(self.digest(image, None, max_bytes)?)
    }

    /// Collects all pages along with content digests for each readable image.
    ///
    /// Images that cannot be read within `max_image_bytes` are omitted from
    /// the returned map so callers can treat their comparison as incomplete.
    ///
    /// # Errors
    ///
    /// Returns an error if page extraction fails.
    pub fn collect_with_image_digests(
        mut self,
        max_image_bytes: usize,
    ) -> Result<(Vec<Page>, ImageDigests)> {
        let mut pages = Vec::new();
        let mut digests = BTreeMap::new();
        let mut first_place: BTreeMap<String, String> = BTreeMap::new();
        let mut multi_keys: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        while let Some(page) = self.next() {
            let page = page?;
            let fills = std::mem::take(&mut self.last_image_fills);
            for (item_index, item) in page.items.iter().enumerate() {
                if let PageItem::Image(image) = item {
                    let fill = fills
                        .iter()
                        .find(|(idx, _)| *idx == item_index)
                        .map(|(_, fill)| *fill);
                    let Ok(Some(digest)) = self.digest(image, fill, max_image_bytes) else {
                        continue;
                    };
                    let place_key = format!("{}@{}:{item_index}", image.key, page.number.get());
                    if multi_keys.contains(&image.key) {
                        digests.insert(place_key, digest);
                    } else if let Some(&existing) = digests.get(&image.key) {
                        if existing != digest {
                            if let Some(prev_place) = first_place.remove(&image.key) {
                                digests.insert(prev_place, existing);
                            }
                            digests.remove(&image.key);
                            multi_keys.insert(image.key.clone());
                            digests.insert(place_key, digest);
                        }
                    } else {
                        digests.insert(image.key.clone(), digest);
                        first_place.insert(image.key.clone(), place_key);
                    }
                }
            }
            pages.push(page);
        }
        Ok((pages, digests))
    }

    fn digest(
        &mut self,
        image: &PageImage,
        fill: Option<Option<(Color, f32)>>,
        max_bytes: usize,
    ) -> PdfResult<Option<[u8; 32]>> {
        let Some(id) = image
            .key
            .split_once(' ')
            .and_then(|(id, _)| id.parse().ok())
        else {
            return Ok(None);
        };
        let Object::Stream(stream) = self.document.get(id)? else {
            return Ok(None);
        };
        let mut hasher = Sha256Hasher::new();
        if let Ok(Some(rgba)) = self.pixels(image, max_bytes) {
            hasher.update(b"rgba\0");
            hasher.update(&rgba.width.to_le_bytes());
            hasher.update(&rgba.height.to_le_bytes());
            hasher.update(&rgba.data);
        } else {
            hasher.update(b"xobj\0");
            hasher.update(&image.width.to_le_bytes());
            hasher.update(&image.height.to_le_bytes());
            if !self.hash_stream_bytes(&stream, max_bytes, &mut hasher)? {
                return Ok(None);
            }
            for key in ["ColorSpace", "BitsPerComponent", "Intent", "SMaskInData"] {
                if !self.hash_dict_entry(&stream.dict, key, 8, max_bytes, &mut hasher)? {
                    return Ok(None);
                }
            }
        }
        for key in ["Decode", "ImageMask", "Mask", "SMask", "Matte"] {
            if !self.hash_dict_entry(&stream.dict, key, 8, max_bytes, &mut hasher)? {
                return Ok(None);
            }
        }
        if matches!(
            self.document.lookup(&stream.dict, "ImageMask")?,
            Object::Bool(true)
        ) {
            let Some(Some((color, alpha))) = fill else {
                return Ok(None);
            };
            hasher.update(b"fill=");
            hash_color(color, alpha, &mut hasher);
            hasher.update(b";");
        }
        Ok(Some(hasher.finish()))
    }

    fn hash_dict_entry(
        &mut self,
        dict: &super::super::parser::Dict,
        key: &str,
        depth: u8,
        max_bytes: usize,
        hasher: &mut Sha256Hasher,
    ) -> PdfResult<bool> {
        hasher.update(key.as_bytes());
        hasher.update(b"=");
        if let Some(Object::Ref(id, _)) = dict.get(key)
            && matches!(self.document.get(*id)?, Object::Null)
        {
            return Ok(false);
        }
        let value = self.document.lookup(dict, key)?;
        if !self.hash_object(&value, depth, max_bytes, hasher)? {
            return Ok(false);
        }
        hasher.update(b";");
        Ok(true)
    }

    fn has_unsupported_codec(&mut self, dict: &super::super::parser::Dict) -> PdfResult<bool> {
        let filter = self.document.lookup(dict, "Filter")?;
        let is_codec = |obj: &Object| {
            obj.as_name()
                .is_some_and(|name| weavon_cos::Filter::from_name(name.as_bytes()).is_none())
        };
        Ok(match &filter {
            Object::Name(_) => is_codec(&filter),
            Object::Array(items) => items.iter().any(is_codec),
            _ => false,
        })
    }

    fn hash_stream_bytes(
        &mut self,
        stream: &Stream,
        max_bytes: usize,
        hasher: &mut Sha256Hasher,
    ) -> PdfResult<bool> {
        if let Ok(Ok(decoded)) = self.document.decode_stream(stream) {
            if decoded.len() > max_bytes {
                return Ok(false);
            }
            hasher.update(b"dec\0");
            hasher.update(&(decoded.len() as u64).to_le_bytes());
            hasher.update(&decoded);
            return Ok(true);
        }
        if !self.has_unsupported_codec(&stream.dict)? {
            return Ok(false);
        }
        if let Some(encoded) = self.document.encoded_stream_bytes(stream)?
            && encoded.len() <= max_bytes
        {
            hasher.update(b"enc\0");
            for key in ["Filter", "DecodeParms"] {
                let value = self.document.lookup(&stream.dict, key)?;
                if !self.hash_object(&value, 6, max_bytes, hasher)? {
                    return Ok(false);
                }
            }
            hasher.update(&(encoded.len() as u64).to_le_bytes());
            hasher.update(&encoded);
            return Ok(true);
        }
        Ok(false)
    }

    fn hash_object(
        &mut self,
        obj: &Object,
        depth: u8,
        max_bytes: usize,
        hasher: &mut Sha256Hasher,
    ) -> PdfResult<bool> {
        if depth == 0 {
            return Ok(false);
        }
        match obj {
            Object::Null => hasher.update(b"N"),
            Object::Bool(b) => hasher.update(&[b'B', u8::from(*b)]),
            Object::Int(n) => {
                hasher.update(b"I");
                hasher.update(&n.to_le_bytes());
            }
            Object::Real(r) => {
                hasher.update(b"R");
                hasher.update(&r.to_bits().to_le_bytes());
            }
            Object::Name(name) => {
                hasher.update(b"/");
                hasher.update(&(name.len() as u64).to_le_bytes());
                hasher.update(name.as_bytes());
            }
            Object::Str(bytes) => {
                hasher.update(b"S");
                hasher.update(&(bytes.len() as u64).to_le_bytes());
                hasher.update(bytes);
            }
            Object::Array(items) => {
                hasher.update(b"[");
                hasher.update(&(items.len() as u64).to_le_bytes());
                for item in items.iter() {
                    if !self.hash_object(item, depth - 1, max_bytes, hasher)? {
                        return Ok(false);
                    }
                }
                hasher.update(b"]");
            }
            Object::Dict(dict) => {
                hasher.update(b"{");
                hasher.update(&(dict.len() as u64).to_le_bytes());
                for (key, value) in dict.iter() {
                    hasher.update(&(key.len() as u64).to_le_bytes());
                    hasher.update(key.as_bytes());
                    if !self.hash_object(value, depth - 1, max_bytes, hasher)? {
                        return Ok(false);
                    }
                }
                hasher.update(b"}");
            }
            Object::Ref(id, _) => {
                let resolved = self.document.get(*id)?;
                return self.hash_object(&resolved, depth - 1, max_bytes, hasher);
            }
            Object::Stream(stream) => {
                hasher.update(b"M");
                if !self.hash_stream_bytes(stream, max_bytes, hasher)? {
                    return Ok(false);
                }
                for key in [
                    "Width",
                    "Height",
                    "BitsPerComponent",
                    "ColorSpace",
                    "Decode",
                    "Matte",
                    "ImageMask",
                    "Interpolate",
                    "Intent",
                    "N",
                    "Alternate",
                ] {
                    if !self.hash_dict_entry(&stream.dict, key, depth - 1, max_bytes, hasher)? {
                        return Ok(false);
                    }
                }
            }
        }
        Ok(true)
    }

    fn pixels(&mut self, image: &PageImage, max_bytes: usize) -> PdfResult<Option<Rgba8>> {
        let Some(id) = image
            .key
            .split_once(' ')
            .and_then(|(id, _)| id.parse().ok())
        else {
            return Ok(None);
        };
        let pixels = u64::from(image.width) * u64::from(image.height);
        if pixels == 0 {
            return Ok(None);
        }
        if pixels > (max_bytes / 4) as u64 {
            return Err(pdf_err(say!("The page images exceed the size limit.")));
        }
        let Object::Stream(stream) = self.document.get(id)? else {
            return Ok(None);
        };
        let dict = &stream.dict;
        let samples = if dict.get("Filter").and_then(Object::as_name) == Some("DCTDecode") {
            self.document
                .encoded_stream_bytes(&stream)?
                .and_then(|bytes| {
                    crate::embedded::image_decode::jpeg_samples(
                        &bytes,
                        self.context,
                        max_bytes,
                        (image.width, image.height),
                    )
                })
        } else {
            if self.document.lookup(dict, "BitsPerComponent")?.as_i64() != Some(8) {
                return Ok(None);
            }
            let channels = match self.document.lookup(dict, "ColorSpace")?.as_name() {
                Some("DeviceGray") => 1,
                Some("DeviceRGB") => 3,
                Some("DeviceCMYK") => 4,
                _ => return Ok(None),
            };
            self.document
                .decode_stream(&stream)?
                .ok()
                .filter(|bytes| bytes.len() == pixels as usize * channels)
        };
        let Some(samples) = samples else {
            return Ok(None);
        };
        let pixels = pixels as usize;
        let channels = samples.len() / pixels;
        if !matches!(channels, 1 | 3 | 4) || samples.len() != pixels * channels {
            return Ok(None);
        }
        let mask = match self.document.lookup(dict, "SMask")? {
            Object::Stream(mask) => self
                .document
                .decode_stream(&mask)?
                .ok()
                .filter(|bytes| bytes.len() == pixels),
            _ => None,
        };
        let mut data = Vec::with_capacity(4 * pixels);
        for (i, sample) in samples.chunks_exact(channels).enumerate() {
            let rgb = match *sample {
                [gray] => [gray; 3],
                [r, g, b] => [r, g, b],
                [c, m, y, k] => [c, m, y].map(|v| 255 - v.saturating_add(k)),
                _ => return Ok(None),
            };
            data.extend_from_slice(&rgb);
            data.push(mask.as_ref().map_or(255, |alpha| alpha[i]));
        }
        Ok(Some(Rgba8 {
            width: image.width,
            height: image.height,
            data,
        }))
    }
}

fn hash_color(color: Color, alpha: f32, hasher: &mut Sha256Hasher) {
    match color {
        Color::Transparent => hasher.update(&[0]),
        Color::Gray { level } => hasher.update(&[1, level]),
        Color::Rgba { r, g, b, a } => hasher.update(&[2, r, g, b, a]),
        Color::Cmyk { c, m, y, k } => hasher.update(&[3, c, m, y, k]),
        _ => hasher.update(&[255]),
    }
    hasher.update(&alpha.to_bits().to_le_bytes());
}
