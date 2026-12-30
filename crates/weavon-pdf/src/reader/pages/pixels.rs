use weavon_core::Result;
use weavon_pages::PageImage;
use weavon_vector::Rgba8;

use super::super::parser::Object;
use super::PdfPages;
use crate::{PdfResult, pdf_err};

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

    #[inline(never)]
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
