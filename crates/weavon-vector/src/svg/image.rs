use crate::VecResult;
use crate::decode::decode_image;
use crate::raster::Rgba8;
use crate::scene::{Group, Item, Transform};

use super::dom::Node;
use super::effects::rect_clip;
use super::style::{StyleState, parse_length};
use super::{SvgParser, push_clip};

const MAX_IMAGE_BYTES: usize = 256 * 1024 * 1024;

#[derive(Default)]
pub(super) struct ImageCache {
    /// The image of each decoded element, by the index of the element.
    decoded: Vec<(usize, Option<Rgba8>)>,
    used_bytes: usize,
}

impl SvgParser<'_> {
    pub(super) fn emit_image(
        &mut self,
        node: &Node<'_>,
        style: &StyleState<'_>,
        xform: Transform,
        items: &mut Vec<Item>,
    ) -> VecResult<()> {
        if !style.visible {
            return Ok(());
        }
        let href = node.href().unwrap_or("").trim();
        let known = self
            .images
            .decoded
            .binary_search_by_key(&node.id, |(id, _)| *id);
        if let Err(at) = known
            && self.draws_effects
        {
            let room = MAX_IMAGE_BYTES - self.images.used_bytes;
            let image = data_uri_bytes(href).and_then(|bytes| decode_image(&bytes, room));
            self.images.used_bytes += image.as_ref().map_or(0, |image| image.data.len());
            self.images.decoded.insert(at, (node.id, image));
        }
        let (Ok(at) | Err(at)) = known;
        let image = self
            .images
            .decoded
            .get(at)
            .and_then(|(_, image)| image.as_ref());
        let image = image.filter(|image| {
            let used = self.images.used_bytes.saturating_add(image.data.len());
            used <= MAX_IMAGE_BYTES
        });
        let Some(image) = image else {
            let start: String = href.chars().take(64).collect();
            self.note_unsupported(
                "image",
                &weavon_ast::join_text!("<image> reference \"", start, "\" is not supported"),
            );
            return Ok(());
        };
        let (image_w, image_h) = (f64::from(image.width), f64::from(image.height));
        let [x, y, width, height] = self.axis_lengths(
            node,
            ["x", "y", "width", "height"],
            style.font_size,
            parse_length,
        );
        let (x, y) = (x.unwrap_or(0.0), y.unwrap_or(0.0));
        let (width, height) = match (width, height) {
            (Some(width), Some(height)) => (width, height),
            (Some(width), None) => (width, width * image_h / image_w),
            (None, Some(height)) => (height * image_w / image_h, height),
            (None, None) => (image_w, image_h),
        };
        if width <= 0.0 || height <= 0.0 {
            return Ok(());
        }
        let ratio = node.attr("preserveAspectRatio").unwrap_or("");
        let ([dx, dy, w, h], slice) = fit(ratio, [image_w, image_h], [width, height]);
        let item = Item::Image {
            x: x + dx,
            y: y + dy,
            width: w,
            height: h,
            rgba_width: image.width,
            rgba_height: image.height,
            rgba: image.data.clone(),
            transform: xform,
            opacity: style.opacity,
        };
        self.images.used_bytes += image.data.len();
        self.charge_item()?;
        let clip = if slice {
            Some(push_clip(
                &style.clip,
                rect_clip([x, y, width, height], xform),
            ))
        } else {
            style.clip.clone()
        };
        items.push(match clip {
            None => item,
            clip => Item::Group(Group {
                items: vec![item],
                filter: None,
                clip,
                mask: None,
                opacity: 1.0,
            }),
        });
        Ok(())
    }
}

fn fit(ratio: &str, [iw, ih]: [f64; 2], [vw, vh]: [f64; 2]) -> ([f64; 4], bool) {
    let mut words = ratio.split_ascii_whitespace();
    let align = words.next().unwrap_or("xMidYMid");
    if align == "none" {
        return ([0.0, 0.0, vw, vh], false);
    }
    let slice = words.next() == Some("slice");
    let (sx, sy) = (vw / iw, vh / ih);
    let scale = if slice { sx.max(sy) } else { sx.min(sy) };
    let (w, h) = (iw * scale, ih * scale);
    let share = |min: &str, max: &str| {
        if align.contains(min) {
            0.0
        } else if align.contains(max) {
            1.0
        } else {
            0.5
        }
    };
    let x = (vw - w) * share("xMin", "xMax");
    let y = (vh - h) * share("YMin", "YMax");
    ([x, y, w, h], slice)
}

fn data_uri_bytes(uri: &str) -> Option<Vec<u8>> {
    let scheme = uri.get(..5)?;
    let (kind, data) = uri.get(5..)?.split_once(',')?;
    if !scheme.eq_ignore_ascii_case("data:") {
        return None;
    }
    let bytes = percent_decoded(data);
    let kind = kind.to_ascii_lowercase();
    if kind.trim_end().ends_with(";base64") {
        base64_decoded(&bytes)
    } else {
        Some(bytes)
    }
}

fn percent_decoded(data: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut rest = data.as_bytes();
    while let Some((&byte, tail)) = rest.split_first() {
        let digit = |at: usize| char::from(*tail.get(at)?).to_digit(16);
        (out, rest) = match (byte, digit(0), digit(1)) {
            (b'%', Some(high), Some(low)) => {
                out.push((high * 16 + low) as u8);
                (out, tail.get(2..).unwrap_or_default())
            }
            _ => {
                out.push(byte);
                (out, tail)
            }
        };
    }
    out
}

fn base64_decoded(text: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut buffer, mut bits) = (0_u32, 0);
    for byte in text {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            byte if byte.is_ascii_whitespace() => continue,
            _ => return None,
        };
        buffer = (buffer << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
        }
    }
    Some(out)
}
