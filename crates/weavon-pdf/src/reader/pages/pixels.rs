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

const MAX_IMAGE_DIGEST_DECODED: usize = 256 << 20;

#[derive(Clone, Copy)]
struct CachedImageDigest {
    base: [u8; 32],
    is_image_mask: bool,
}

impl PdfPages<'_> {
    /// Decode an image object from a page of this PDF for a preview.
    /// Returns no pixels for an unsupported encoding.
    ///
    /// # Errors
    ///
    /// Returns an error if the image exceeds the byte budget or the reader
    /// cannot resolve the stream.
    pub fn image_pixels(&mut self, image: &PageImage, max_bytes: usize) -> Result<Option<Rgba8>> {
        Ok(self.pixels(image, max_bytes, None)?)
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
        let mut image_budget = MAX_IMAGE_DIGEST_DECODED;
        Ok(self
            .base_digest(image, max_bytes, &mut image_budget)?
            .and_then(|cached| finalize_digest(cached, None)))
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
        self,
        max_image_bytes: usize,
    ) -> Result<(Vec<Page>, ImageDigests)> {
        self.collect_with_image_digests_budget(max_image_bytes, MAX_IMAGE_DIGEST_DECODED)
    }

    fn collect_with_image_digests_budget(
        mut self,
        max_image_bytes: usize,
        mut image_budget: usize,
    ) -> Result<(Vec<Page>, ImageDigests)> {
        let mut pages = Vec::new();
        let mut digests = BTreeMap::new();
        let mut base_cache: BTreeMap<(String, u32, u32), Option<CachedImageDigest>> =
            BTreeMap::new();
        while let Some(page) = self.next() {
            let page = page?;
            let fills = std::mem::take(&mut self.last_image_fills);
            for (item_index, item) in page.items.iter().enumerate() {
                if let PageItem::Image(image) = item {
                    let cache_key = (image.key.clone(), image.width, image.height);
                    let cached = if let Some(&entry) = base_cache.get(&cache_key) {
                        entry
                    } else {
                        let entry = self
                            .base_digest(image, max_image_bytes, &mut image_budget)
                            .ok()
                            .flatten();
                        base_cache.insert(cache_key, entry);
                        entry
                    };
                    let Some(cached) = cached else {
                        continue;
                    };
                    if !cached.is_image_mask {
                        digests.entry(image.key.clone()).or_insert(cached.base);
                        continue;
                    }
                    let fill = fills
                        .iter()
                        .find(|(idx, _)| *idx == item_index)
                        .map(|(_, fill)| *fill);
                    let Some(digest) = finalize_digest(cached, fill) else {
                        continue;
                    };
                    let place_key = format!("{}@{}:{item_index}", image.key, page.number.get());
                    digests.insert(place_key, digest);
                }
            }
            pages.push(page);
        }
        Ok((pages, digests))
    }

    fn base_digest(
        &mut self,
        image: &PageImage,
        max_bytes: usize,
        image_budget: &mut usize,
    ) -> PdfResult<Option<CachedImageDigest>> {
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
        match self.pixels(image, max_bytes, Some(image_budget)) {
            Ok(Some(rgba)) => {
                hasher.update(b"rgba\0");
                hasher.update(&rgba.width.to_le_bytes());
                hasher.update(&rgba.height.to_le_bytes());
                hasher.update(&rgba.data);
            }
            Ok(None) => {
                hasher.update(b"xobj\0");
                hasher.update(&image.width.to_le_bytes());
                hasher.update(&image.height.to_le_bytes());
                if !self.hash_stream_bytes(&stream, max_bytes, image_budget, &mut hasher)? {
                    return Ok(None);
                }
                for key in ["ColorSpace", "BitsPerComponent", "Intent", "SMaskInData"] {
                    if !self.hash_dict_entry(
                        &stream.dict,
                        key,
                        8,
                        max_bytes,
                        image_budget,
                        &mut hasher,
                    )? {
                        return Ok(None);
                    }
                }
            }
            Err(_) => return Ok(None),
        }
        for key in ["Decode", "ImageMask", "Mask", "SMask", "Matte"] {
            if !self.hash_dict_entry(&stream.dict, key, 8, max_bytes, image_budget, &mut hasher)? {
                return Ok(None);
            }
        }
        let is_image_mask = matches!(
            self.document.lookup(&stream.dict, "ImageMask")?,
            Object::Bool(true)
        );
        Ok(Some(CachedImageDigest {
            base: hasher.finish(),
            is_image_mask,
        }))
    }

    fn hash_dict_entry(
        &mut self,
        dict: &super::super::parser::Dict,
        key: &str,
        depth: u8,
        max_bytes: usize,
        image_budget: &mut usize,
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
        if !self.hash_object(&value, depth, max_bytes, image_budget, hasher)? {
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
        image_budget: &mut usize,
        hasher: &mut Sha256Hasher,
    ) -> PdfResult<bool> {
        if let Ok(Ok(decoded)) =
            self.document
                .decode_stream_with_budget(stream, max_bytes, image_budget)
        {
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
                if !self.hash_object(&value, 6, max_bytes, image_budget, hasher)? {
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
        image_budget: &mut usize,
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
                    if !self.hash_object(item, depth - 1, max_bytes, image_budget, hasher)? {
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
                    if !self.hash_object(value, depth - 1, max_bytes, image_budget, hasher)? {
                        return Ok(false);
                    }
                }
                hasher.update(b"}");
            }
            Object::Ref(id, _) => {
                let resolved = self.document.get(*id)?;
                return self.hash_object(&resolved, depth - 1, max_bytes, image_budget, hasher);
            }
            Object::Stream(stream) => {
                hasher.update(b"M");
                if !self.hash_stream_bytes(stream, max_bytes, image_budget, hasher)? {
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
                    if !self.hash_dict_entry(
                        &stream.dict,
                        key,
                        depth - 1,
                        max_bytes,
                        image_budget,
                        hasher,
                    )? {
                        return Ok(false);
                    }
                }
            }
        }
        Ok(true)
    }

    fn pixels(
        &mut self,
        image: &PageImage,
        max_bytes: usize,
        mut image_budget: Option<&mut usize>,
    ) -> PdfResult<Option<Rgba8>> {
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
            if image_budget.is_some() {
                return Ok(None);
            }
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
            let decoded = match image_budget.as_deref_mut() {
                Some(budget) => self
                    .document
                    .decode_stream_with_budget(&stream, max_bytes, budget)?,
                None => self.document.decode_stream(&stream)?,
            };
            decoded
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
            Object::Stream(mask) => {
                let decoded = match image_budget {
                    Some(budget) => self
                        .document
                        .decode_stream_with_budget(&mask, max_bytes, budget)?,
                    None => self.document.decode_stream(&mask)?,
                };
                decoded.ok().filter(|bytes| bytes.len() == pixels)
            }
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

fn finalize_digest(
    cached: CachedImageDigest,
    fill: Option<Option<(Color, f32)>>,
) -> Option<[u8; 32]> {
    if !cached.is_image_mask {
        return Some(cached.base);
    }
    let Some(Some((color, alpha))) = fill else {
        return None;
    };
    let mut hasher = Sha256Hasher::new();
    hasher.update(b"mask\0");
    hasher.update(&cached.base);
    hasher.update(b"fill=");
    hash_color(color, alpha, &mut hasher);
    hasher.update(b";");
    Some(hasher.finish())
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

#[cfg(test)]
mod tests {
    use flate2::Compression;
    use flate2::write::ZlibEncoder;
    use std::io::Write;
    use weavon_core::Context;

    fn shared_logo_pdf(page_count: usize, rgb: [u8; 3]) -> Vec<u8> {
        let mut raw = Vec::with_capacity(3 * 1000 * 1000);
        for _ in 0..1_000_000 {
            raw.extend_from_slice(&rgb);
        }
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::fast());
        enc.write_all(&raw).expect("compress image");
        let compressed = enc.finish().expect("finish zlib");

        let kids: String = (0..page_count)
            .map(|i| format!("{} 0 R", 5 + i))
            .collect::<Vec<_>>()
            .join(" ");
        let content = b"q 100 0 0 100 50 50 cm /I Do Q";
        let mut objs: Vec<Vec<u8>> = vec![
            b"<</Type/Catalog/Pages 2 0 R>>".to_vec(),
            format!("<</Type/Pages/Count {page_count}/Kids[{kids}]>>").into_bytes(),
            [
                format!(
                    "<</Type/XObject/Subtype/Image/Width 1000/Height 1000/ColorSpace/DeviceRGB/BitsPerComponent 8/Filter/FlateDecode/Length {}>>stream\n",
                    compressed.len()
                )
                .into_bytes(),
                compressed,
                b"\nendstream".to_vec(),
            ]
            .concat(),
            [
                format!("<</Length {}>>stream\n", content.len()).into_bytes(),
                content.to_vec(),
                b"\nendstream".to_vec(),
            ]
            .concat(),
        ];
        let page_obj = b"<</Type/Page/Parent 2 0 R/MediaBox[0 0 300 300]/Contents 4 0 R/Resources<</XObject<</I 3 0 R>>>>>>".to_vec();
        for _ in 0..page_count {
            objs.push(page_obj.clone());
        }
        let mut out = b"%PDF-1.7\n".to_vec();
        let mut offs = Vec::with_capacity(objs.len());
        for (i, obj) in objs.iter().enumerate() {
            offs.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
            out.extend_from_slice(obj);
            out.extend_from_slice(b"\nendobj\n");
        }
        let xref = out.len();
        out.extend_from_slice(
            format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes(),
        );
        for off in offs {
            out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer<</Size {}/Root 1 0 R>>\nstartxref\n{xref}\n%%EOF\n",
                objs.len() + 1
            )
            .as_bytes(),
        );
        out
    }

    fn distinct_images_pdf(page_count: usize, width: u32, height: u32) -> Vec<u8> {
        let kids: String = (0..page_count)
            .map(|i| format!("{} 0 R", 5 + 2 * i))
            .collect::<Vec<_>>()
            .join(" ");
        let content = b"BT /F1 12 Tf 20 20 Td (PageText) Tj ET q 100 0 0 100 50 50 cm /I Do Q";
        let mut objs: Vec<Vec<u8>> = vec![
            b"<</Type/Catalog/Pages 2 0 R>>".to_vec(),
            format!("<</Type/Pages/Count {page_count}/Kids[{kids}]>>").into_bytes(),
            b"<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>".to_vec(),
            [
                format!("<</Length {}>>stream\n", content.len()).into_bytes(),
                content.to_vec(),
                b"\nendstream".to_vec(),
            ]
            .concat(),
        ];
        let pixel_count = (width as usize) * (height as usize);
        for i in 0..page_count {
            let img_id = 6 + 2 * i;
            objs.push(
                format!(
                    "<</Type/Page/Parent 2 0 R/MediaBox[0 0 300 300]/Contents 4 0 R/Resources<</Font<</F1 3 0 R>>/XObject<</I {img_id} 0 R>>>>>>"
                )
                .into_bytes(),
            );
            let mut raw = Vec::with_capacity(3 * pixel_count);
            let rgb = [i as u8, 0x20, 0x40];
            for _ in 0..pixel_count {
                raw.extend_from_slice(&rgb);
            }
            let mut enc = ZlibEncoder::new(Vec::new(), Compression::fast());
            enc.write_all(&raw).expect("compress image");
            let compressed = enc.finish().expect("finish zlib");
            objs.push(
                [
                    format!(
                        "<</Type/XObject/Subtype/Image/Width {width}/Height {height}/ColorSpace/DeviceRGB/BitsPerComponent 8/Filter/FlateDecode/Length {}>>stream\n",
                        compressed.len()
                    )
                    .into_bytes(),
                    compressed,
                    b"\nendstream".to_vec(),
                ]
                .concat(),
            );
        }
        let mut out = b"%PDF-1.7\n".to_vec();
        let mut offs = Vec::with_capacity(objs.len());
        for (i, obj) in objs.iter().enumerate() {
            offs.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
            out.extend_from_slice(obj);
            out.extend_from_slice(b"\nendobj\n");
        }
        let xref = out.len();
        out.extend_from_slice(
            format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes(),
        );
        for off in offs {
            out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer<</Size {}/Root 1 0 R>>\nstartxref\n{xref}\n%%EOF\n",
                objs.len() + 1
            )
            .as_bytes(),
        );
        out
    }

    #[test]
    fn collect_with_image_digests_handles_25_distinct_large_images_and_over_budget_fallback() {
        let context = Context::pure();
        let pdf_25 = distinct_images_pdf(25, 1000, 1000);
        let (pages, digests) = crate::extract_pdf_pages(&pdf_25, &context)
            .expect("open 25-image pdf")
            .collect_with_image_digests(16 << 20)
            .expect("collect 25 distinct images without decode-budget failure");
        assert_eq!(pages.len(), 25);
        assert_eq!(digests.len(), 25);

        let pdf_small = distinct_images_pdf(6, 200, 200);
        let (pages_cap, digests_cap) = crate::extract_pdf_pages(&pdf_small, &context)
            .expect("open 6-image pdf")
            .collect_with_image_digests_budget(16 << 20, 3 * 3 * 200 * 200)
            .expect("over-budget images must not abort page text extraction");
        assert_eq!(pages_cap.len(), 6);
        assert_eq!(digests_cap.len(), 3);
        assert!(pages_cap[5].items.iter().any(
            |item| matches!(item, weavon_pages::PageItem::GlyphRun(run) if run.text == "PageText")
        ));
    }

    #[test]
    fn collect_with_image_digests_reuses_cached_xobject_across_60_pages() {
        let context = Context::pure();
        let pdf_a = shared_logo_pdf(60, [0x20, 0x40, 0x80]);
        let pdf_b = shared_logo_pdf(60, [0x20, 0x40, 0x81]);
        let (pages_a, digests_a) = crate::extract_pdf_pages(&pdf_a, &context)
            .expect("open pdf_a")
            .collect_with_image_digests(16 << 20)
            .expect("collect 60-page pdf_a");
        let (pages_b, digests_b) = crate::extract_pdf_pages(&pdf_b, &context)
            .expect("open pdf_b")
            .collect_with_image_digests(16 << 20)
            .expect("collect 60-page pdf_b");
        assert_eq!(pages_a.len(), 60);
        assert_eq!(pages_b.len(), 60);
        assert_eq!(digests_a.len(), 1);
        assert_eq!(digests_b.len(), 1);
        assert_ne!(digests_a, digests_b);
    }
}
