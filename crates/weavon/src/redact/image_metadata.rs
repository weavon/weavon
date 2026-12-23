//! Removes and reports the metadata of JPEG, PNG and GIF images.

pub(super) type ImageScrubber = fn(&[u8]) -> Option<Vec<u8>>;

fn is_full(mut body: &[u8], table_len: impl Fn(&[u8]) -> Option<usize>) -> bool {
    while !body.is_empty() {
        let Some(rest) = table_len(body).and_then(|len| body.get(len..)) else {
            return false;
        };
        body = rest;
    }
    true
}

fn is_jpeg_frame(marker: u8) -> bool {
    matches!(marker, 0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf)
}

/// A segment that a decoder needs has no other bytes (ISO/IEC 10918-1, Annex B).
/// The JFIF header and the Adobe header set how a decoder shows the colors.
fn is_allowed_jpeg_segment(marker: u8, payload: &[u8]) -> bool {
    match marker {
        0xc4 => is_full(payload, |table| {
            let counts = table.get(1..17)?.iter();
            let values = counts.map(|&count| usize::from(count)).sum::<usize>();
            (table.first()? & !0x13 == 0 && values <= 256).then_some(17 + values)
        }),
        0xcc => is_full(payload, |table| (table.first()? & !0x13 == 0).then_some(2)),
        0xdb => is_full(payload, |table| match table.first()? {
            0..=3 => Some(65),
            0x10..=0x13 => Some(129),
            _ => None,
        }),
        0xdc | 0xdd => payload.len() == 2,
        0xda => {
            let Some((&count @ 1..=4, fields)) = payload.split_first() else {
                return false;
            };
            let Some((selectors, &[start, end, bits])) = fields.split_last_chunk() else {
                return false;
            };
            let (pairs, rest) = selectors.as_chunks::<2>();
            rest.is_empty()
                && pairs.len() == usize::from(count)
                && pairs.iter().all(|[_, tables]| tables & !0x33 == 0)
                && start <= 63
                && end <= 63
                && (end == 0 || start <= end)
                && bits >> 4 <= 13
                && bits & 0xf <= 13
        }
        _ if is_jpeg_frame(marker) => {
            let &[precision, _, _, x1, x2, count, ref fields @ ..] = payload else {
                return false;
            };
            let is_precision = match marker {
                0xc0 => precision == 8,
                0xc3 | 0xc7 | 0xcb | 0xcf => (2..=16).contains(&precision),
                _ => matches!(precision, 8 | 12),
            };
            let (components, rest) = fields.as_chunks::<3>();
            let is_factor = |factor| (1..=4).contains(&factor);
            is_precision
                && x1 | x2 != 0
                && count != 0
                && rest.is_empty()
                && components.len() == usize::from(count)
                && components.iter().all(|&[_, factors, table]| {
                    is_factor(factors >> 4) && is_factor(factors & 0xf) && table <= 3
                })
        }
        0xe0 => matches!(
            payload.strip_prefix(b"JFIF\0"),
            Some([1, 0..=2, 0..=2, x1 @ ..b' ', x2, y1 @ ..b' ', y2, 0, 0])
                if x1 | x2 != 0 && y1 | y2 != 0
        ),
        0xee => matches!(
            payload.strip_prefix(b"Adobe"),
            Some([0, 100 | 101, 0 | 0x40 | 0x80 | 0xc0, 0, 0, 0, 0..=2])
        ),
        _ => false,
    }
}

// Check marker framing up to the end of the primary JPEG image.
// When `leaks` is `Some`, collects surviving metadata segment descriptions;
// when `None`, validates framing and returns the stripped JPEG bytes.
#[inline(never)]
fn scan_jpeg(bytes: &[u8], mut leaks: Option<&mut Vec<String>>) -> Option<Vec<u8>> {
    if !bytes.starts_with(b"\xff\xd8") {
        return None;
    }
    let strict = leaks.is_none();
    let mut pos = 2;
    let mut scanned = false;
    let mut frame_components = 0_u8;
    let mut entropy = false;
    let mut headers = 0_u16;
    let mut removed = Vec::new();
    while pos < bytes.len() {
        if entropy {
            pos += bytes.get(pos..)?.iter().position(|&b| b == 0xff)?;
        }
        let start = pos;
        if bytes.get(pos) != Some(&0xff) {
            return None;
        }
        while bytes.get(pos) == Some(&0xff) {
            pos += 1;
        }
        let marker = *bytes.get(pos)?;
        pos += 1;
        if entropy && matches!(marker, 0x00 | 0x01 | 0xd0..=0xd7) {
            continue;
        }
        if marker == 0xd9 {
            if let Some(out) = leaks
                && pos < bytes.len()
            {
                out.push("JPEG trailing data".to_owned());
            }
            if !strict || !scanned {
                return None;
            }
            let mut clean = Vec::new();
            let mut previous = 0;
            for (start, end) in removed {
                clean.extend_from_slice(bytes.get(previous..start)?);
                previous = end;
            }
            clean.extend_from_slice(bytes.get(previous..pos)?);
            return Some(clean);
        }
        if marker == 0x01 {
            entropy = false;
            continue;
        }
        if !(0xc0..=0xfe).contains(&marker) || matches!(marker, 0xd0..=0xd8) {
            return None;
        }
        let size = usize::from(u16::from_be_bytes(
            bytes.get(pos..pos + 2)?.try_into().ok()?,
        ));
        let segment = bytes.get(pos..pos + size)?;
        if size < 2 {
            return None;
        }
        pos += size;
        let payload = segment.get(2..).unwrap_or(&[]);
        let is_allowed = is_allowed_jpeg_segment(marker, payload);
        entropy = marker == 0xda;
        if strict {
            let is_frame = is_jpeg_frame(marker);
            if (is_frame || entropy) && !is_allowed {
                return None;
            }
            if is_frame {
                frame_components = *payload.get(5)?;
            }
            if entropy && *payload.first()? > frame_components {
                return None;
            }
            scanned |= entropy;
        }
        let header = if marker < 0xe0 {
            0
        } else {
            1 << (marker & 0x0f)
        };
        if is_allowed && headers & header == 0 {
            headers |= header;
        } else if let Some(out) = leaks.as_deref_mut() {
            if marker < 0xe0 {
                out.push("JPEG invalid segment".to_owned());
            } else if marker == 0xe1 {
                let kind = if payload.starts_with(b"Exif\0") {
                    "JPEG APP1 EXIF segment"
                } else if payload.starts_with(b"http://ns.adobe.com/xap/") {
                    "JPEG APP1 XMP segment"
                } else {
                    "JPEG APP1 metadata segment"
                };
                out.push(kind.to_owned());
            } else if marker == 0xfe {
                out.push("JPEG COM comment segment".to_owned());
            } else if marker >= 0xf0 {
                out.push("JPEG extension segment".to_owned());
            } else {
                out.push(weavon_ast::join_text!(
                    "JPEG APP",
                    marker - 0xe0,
                    " metadata segment"
                ));
            }
        } else {
            removed.push((start, pos));
        }
    }
    None
}

pub(super) const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

const TEXT_FREE_MAX: u32 = 1_000_000;

#[derive(Default)]
struct PngChunks {
    kinds: Vec<[u8; 4]>,
    width: u32,
    height: u32,
    depth: u8,
    color: u8,
    palette: usize,
    sequence: u32,
}

impl PngChunks {
    fn keep(&mut self, kind: [u8; 4], data: &[u8]) -> bool {
        let number = |index: usize| {
            let numbers = data.as_chunks().0;
            numbers.get(index).map_or(0, |n| u32::from_be_bytes(*n))
        };
        let size = data.len();
        if self.kinds.is_empty() {
            let &[.., depth, color, 0, 0, 0 | 1] = data else {
                return false;
            };
            let valid = matches!(
                (color, depth),
                (0 | 3, 1 | 2 | 4 | 8) | (2 | 4 | 6, 8) | (0 | 2 | 4 | 6, 16)
            );
            if &kind != b"IHDR" || size != 13 || !valid {
                return false;
            }
            self.kinds.push(kind);
            self.width = number(0);
            self.height = number(1);
            self.depth = depth;
            self.color = color;
            return true;
        }
        let has = |kind: &[u8; 4]| self.kinds.contains(kind);
        let placed = match &kind {
            b"IDAT" | b"IEND" => true,
            b"fcTL" => has(b"acTL"),
            b"fdAT" => has(b"acTL") && has(b"IDAT"),
            _ => !has(&kind) && !has(b"IDAT"),
        };
        let colors = if matches!(self.color, 0 | 4) { 1 } else { 3 };
        let is_color = || {
            size == 2 * colors
                && data
                    .as_chunks()
                    .0
                    .iter()
                    .all(|sample| u32::from(u16::from_be_bytes(*sample)) >> self.depth == 0)
        };
        let fits = |offset: u32, length: u32, limit: u32| {
            length > 0 && offset.checked_add(length).is_some_and(|end| end <= limit)
        };
        let is_positive = |index| (1..=TEXT_FREE_MAX).contains(&number(index));
        let valid = match &kind {
            b"IDAT" => true,
            b"IEND" => size == 0,
            b"PLTE" => {
                self.color == 3 && size > 0 && size.is_multiple_of(3) && size <= 3 << self.depth
            }
            b"tRNS" => match self.color {
                0 | 2 => is_color(),
                3 => size > 0 && size <= self.palette,
                _ => false,
            },
            b"bKGD" => match (self.color, data) {
                (3, &[index]) => usize::from(index) < self.palette,
                (3, _) => false,
                _ => is_color(),
            },
            b"sBIT" => {
                let depth = if self.color == 3 { 8 } else { self.depth };
                size == colors + usize::from(self.color >= 4)
                    && data.iter().all(|bits| (1..=depth).contains(bits))
            }
            b"sRGB" => matches!(data, [0..=3]),
            b"cICP" => matches!(data, [0..=22, 0..=18, 0, 0 | 1]),
            b"gAMA" => size == 4 && is_positive(0),
            b"cHRM" => size == 32 && (0..8).all(|index| number(index) <= 100_000),
            b"pHYs" => matches!(data, [.., 0 | 1]) && size == 9 && is_positive(0) && is_positive(1),
            b"acTL" => size == 8 && is_positive(0) && number(0) > 1 && number(1) <= TEXT_FREE_MAX,
            b"fcTL" => {
                size == 26
                    && number(0) == self.sequence
                    && fits(number(3), number(1), self.width)
                    && fits(number(4), number(2), self.height)
                    && matches!(data, [.., 0..=2, 0 | 1])
            }
            b"fdAT" => size >= 4 && number(0) == self.sequence,
            _ => false,
        };
        if !placed || !valid {
            return false;
        }
        match &kind {
            b"PLTE" => self.palette = size / 3,
            b"fcTL" | b"fdAT" => self.sequence += 1,
            _ => {}
        }
        if !self.kinds.contains(&kind) {
            self.kinds.push(kind);
        }
        true
    }
}

#[inline(never)]
fn scan_png(bytes: &[u8], mut leaks: Option<&mut Vec<String>>) -> Option<Vec<u8>> {
    let mut remaining = bytes.strip_prefix(PNG_SIGNATURE)?;
    let mut clean = PNG_SIGNATURE.to_vec();
    let mut chunks = PngChunks::default();
    loop {
        let size = u32::from_be_bytes(*remaining.first_chunk()?);
        if size > i32::MAX as u32 {
            return None;
        }
        let end = size as usize + 8;
        let (chunk, rest) = remaining.split_at_checked(end + 4)?;
        let kind = *chunk.get(4..)?.first_chunk::<4>()?;
        let keep = chunks.keep(kind, chunk.get(8..end)?);
        if let Some(out) = leaks.as_deref_mut() {
            if !keep {
                let name = std::str::from_utf8(&kind).unwrap_or("meta");
                out.push(weavon_ast::join_text!("PNG ", name, " metadata chunk"));
            }
            if &kind == b"IEND" {
                if !rest.is_empty() {
                    out.push("PNG trailing data".to_owned());
                }
                return None;
            }
        } else {
            let crc = u32::from_be_bytes(*chunk.last_chunk()?);
            if crc != png_crc(chunk.get(4..end)?)
                || !kind.iter().all(u8::is_ascii_alphabetic)
                || (!keep && (chunks.kinds.is_empty() || matches!(&kind, b"IHDR" | b"IEND")))
            {
                return None;
            }
            if keep {
                clean.extend_from_slice(chunk);
            }
            if &kind == b"IEND" {
                return chunks.kinds.contains(b"IDAT").then_some(clean);
            }
        }
        remaining = rest;
    }
}

pub(super) fn png_crc(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 * (crc & 1));
        }
    }
    !crc
}

fn gif_extension_leak(label: u8, body: &[u8]) -> Option<&'static str> {
    match (label, body) {
        (0xf9, [4, 0..=0x1f, _, _, _, 0, ..]) => None,
        (0xff, [11, app @ ..])
            if matches!(
                app.strip_prefix(b"NETSCAPE2.0")
                    .or_else(|| app.strip_prefix(b"ANIMEXTS1.0")),
                Some([3, 1, _, _, 0, ..])
            ) =>
        {
            None
        }
        (0xfe, _) => Some("GIF comment extension"),
        (0xff, _) => Some("GIF application extension"),
        (0xf9, _) => Some("GIF graphic control extension"),
        (0x01, _) => Some("GIF plain text extension"),
        _ => Some("GIF unknown extension"),
    }
}

#[inline(never)]
fn scan_gif(bytes: &[u8], mut leaks: Option<&mut Vec<String>>) -> Option<Vec<u8>> {
    if !matches!(bytes.get(..6)?, b"GIF87a" | b"GIF89a") {
        return None;
    }
    let table_size = |packed: u8| {
        if packed & 0x80 == 0 {
            0
        } else {
            3 << ((packed & 7) + 1)
        }
    };
    let mut pos = 13 + table_size(*bytes.get(10)?);
    let mut clean = if leaks.is_none() {
        bytes.get(..pos)?.to_vec()
    } else {
        Vec::new()
    };
    while let Some(&kind) = bytes.get(pos) {
        let start = pos;
        let leak = match kind {
            0x3b => {
                let Some(out) = leaks else {
                    clean.push(kind);
                    return Some(clean);
                };
                if pos + 1 < bytes.len() {
                    out.push("GIF trailing data".to_owned());
                }
                return None;
            }
            0x2c => {
                pos += 11 + table_size(*bytes.get(pos + 9)?);
                None
            }
            0x21 => {
                let label = *bytes.get(pos + 1)?;
                pos += 2;
                gif_extension_leak(label, bytes.get(pos..)?)
            }
            _ => return None,
        };
        if let (Some(name), Some(out)) = (leak, leaks.as_deref_mut()) {
            out.push(name.to_owned());
        }
        loop {
            let size = usize::from(*bytes.get(pos)?);
            pos += 1 + size;
            if size == 0 {
                break;
            }
        }
        if leak.is_none() && leaks.is_none() {
            clean.extend_from_slice(bytes.get(start..pos)?);
        }
    }
    None
}

pub(super) fn strip_jpeg(bytes: &[u8]) -> Option<Vec<u8>> {
    scan_jpeg(bytes, None)
}

pub(super) fn strip_png(bytes: &[u8]) -> Option<Vec<u8>> {
    scan_png(bytes, None)
}

pub(super) fn strip_gif(bytes: &[u8]) -> Option<Vec<u8>> {
    scan_gif(bytes, None)
}

/// Strips metadata from JPEG, PNG, or GIF bytes. This includes an ICC profile
/// and the EXIF orientation, so the image can look different.
///
/// Returns `Some(clean_bytes)` when the input is a valid JPEG, PNG, or GIF
/// (even if no metadata chunks were present), or `None` for unrecognized or
/// malformed image bytes.
pub fn scrub_image_metadata(bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.starts_with(b"\xff\xd8") {
        scan_jpeg(bytes, None)
    } else if bytes.starts_with(PNG_SIGNATURE) {
        strip_png(bytes)
    } else if bytes.starts_with(b"GIF") {
        scan_gif(bytes, None)
    } else {
        None
    }
}

/// Inspects raw JPEG, PNG, or GIF bytes and returns a description of each
/// segment, chunk, extension, or trailing data that [`scrub_image_metadata`]
/// removes.
pub fn image_metadata_leaks(bytes: &[u8]) -> Vec<String> {
    let mut leaks = Vec::new();
    if bytes.starts_with(b"\xff\xd8") {
        let _ = scan_jpeg(bytes, Some(&mut leaks));
    } else if bytes.starts_with(PNG_SIGNATURE) {
        let _ = scan_png(bytes, Some(&mut leaks));
    } else if bytes.starts_with(b"GIF") {
        let _ = scan_gif(bytes, Some(&mut leaks));
    }
    leaks
}

#[cfg(test)]
mod tests {
    use super::{PNG_SIGNATURE, image_metadata_leaks, png_crc, scrub_image_metadata};

    const JFIF: &[u8] = b"\xff\xe0\x00\x10JFIF\0\x01\x02\x01\x01\x2c\x01\x2c\0\0";
    const GIF_HEADER: &[u8] = b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff";
    const GIF_FRAME: &[u8] =
        b"\x21\xf9\x04\x05\x0a\0\x01\0\x2c\0\0\0\0\x01\0\x01\0\0\x02\x02\x44\x01\0";

    #[track_caller]
    fn assert_clean(image: &[u8]) {
        assert_eq!(image_metadata_leaks(image), Vec::<String>::new());
        assert_eq!(scrub_image_metadata(image).as_deref(), Some(image));
    }

    #[track_caller]
    fn assert_removed(head: &[u8], part: &[u8], tail: &[u8], leak: &str) {
        let image = [head, part, tail].concat();
        assert_eq!(image_metadata_leaks(&image), [leak]);
        let clean = [head, tail].concat();
        assert_eq!(scrub_image_metadata(&image), Some(clean.clone()));
        assert_clean(&clean);
    }

    #[track_caller]
    fn assert_trailing_bytes_removed(image: &[u8], leak: &str) {
        assert_clean(image);
        for tail in [b"\0".as_slice(), b"FALCON", image] {
            let long = [image, tail].concat();
            assert_eq!(image_metadata_leaks(&long), [leak]);
            assert_eq!(scrub_image_metadata(&long).as_deref(), Some(image));
        }
    }

    fn segment(marker: u8, payload: &[u8]) -> Vec<u8> {
        let size = (payload.len() as u16 + 2).to_be_bytes();
        [&[0xff, marker], size.as_slice(), payload].concat()
    }

    fn scans(frame: u8) -> Vec<u8> {
        let sof = segment(frame, &[8, 0, 8, 0, 8, 1, 1, 0x11, 0]);
        let first = segment(0xda, &[1, 1, 0, 0, 0, 1]);
        let second = segment(0xda, &[1, 1, 0, 1, 63, 0]);
        [
            &sof,
            &first,
            b"\x12\xff\0\x34\xff\xd0\x56".as_slice(),
            &second,
            b"\x78\xff\xd9",
        ]
        .concat()
    }

    fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let body = [kind.as_slice(), data].concat();
        let size = (data.len() as u32).to_be_bytes();
        [&size, body.as_slice(), &png_crc(&body).to_be_bytes()].concat()
    }

    fn png_header(depth: u8, color: u8) -> Vec<u8> {
        let header = chunk(b"IHDR", &[0, 0, 0, 4, 0, 0, 0, 4, depth, color, 0, 0, 0]);
        [PNG_SIGNATURE, &header].concat()
    }

    fn png_tail() -> Vec<u8> {
        [chunk(b"IDAT", b"data"), chunk(b"IEND", b"")].concat()
    }

    fn frame_control(sequence: u8, [width, height, x, y]: [u8; 4], modes: [u8; 2]) -> Vec<u8> {
        let mut data = Vec::new();
        for number in [sequence, width, height, x, y] {
            data.extend([0, 0, 0, number]);
        }
        data.extend(b"\x03\xe8\x03\xe8");
        data.extend(modes);
        chunk(b"fcTL", &data)
    }

    #[test]
    fn images_of_the_repository_stay_clean() {
        for png in [
            include_bytes!("../../../../assets/weavon-wordmark-light.png").as_slice(),
            include_bytes!("../../../../assets/weavon-avatar.png"),
            include_bytes!("../../../../site/assets/favicon-48.png"),
        ] {
            assert_trailing_bytes_removed(png, "PNG trailing data");
        }
        for jpeg in [
            include_bytes!("../../../../plugins/ocr/tests/fixtures/line.jpg").as_slice(),
            include_bytes!("../../../../plugins/ocr/tests/fixtures/layout.jpg"),
        ] {
            assert_trailing_bytes_removed(jpeg, "JPEG trailing data");
        }
        let photo = include_bytes!("../../../weavon-pdf/tests/fixtures/rgb.jpg");
        assert_eq!(
            image_metadata_leaks(photo),
            ["JPEG APP1 EXIF segment", "JPEG APP13 metadata segment"]
        );
        assert_clean(&scrub_image_metadata(photo).unwrap());
    }

    #[test]
    fn jpeg_keeps_the_headers_that_set_colors() {
        for flags in [0, 0x40, 0x80, 0xc0] {
            let adobe = segment(
                0xee,
                &[b"Adobe\0\x64", [flags].as_slice(), b"\0\0\0\x02"].concat(),
            );
            for frame in [0xc0, 0xc2] {
                let tail = scans(frame);
                assert_clean(&[b"\xff\xd8", JFIF, &tail].concat());
                assert_clean(&[b"\xff\xd8", adobe.as_slice(), &tail].concat());
                assert_clean(&[b"\xff\xd8", JFIF, &adobe, &tail].concat());
            }
        }
    }

    #[test]
    fn jpeg_removes_a_second_color_header() {
        let adobe = segment(0xee, b"Adobe\0\x64\x80\0\0\0\x02");
        let head = [b"\xff\xd8", JFIF, &adobe].concat();
        let tail = scans(0xc0);
        assert_removed(&head, JFIF, &tail, "JPEG APP0 metadata segment");
        assert_removed(&head, &adobe, &tail, "JPEG APP14 metadata segment");
    }

    #[test]
    fn jpeg_removes_invalid_and_reserved_segments() {
        let head = [b"\xff\xd8", JFIF].concat();
        let tail = scans(0xc0);
        let restarts = segment(0xdd, &[0, 4]);
        let lines = segment(0xdc, &[0, 8]);
        let conditioning = segment(0xcc, &[0x01, 0x10, 0x13, 0x3f]);
        assert_clean(
            &[&head, &restarts, &conditioning, &lines, &tail]
                .map(Vec::as_slice)
                .concat(),
        );
        for (marker, payload) in [
            (0xc8, b"FALCON".as_slice()),
            (0xc8, b""),
            (0xcc, b"FALCON"),
            (0xcc, b"\x01\x10\x13"),
            (0xdc, b"\0\x08FALCON"),
            (0xdc, b"\0"),
            (0xdd, b"\0\x04FALCON"),
            (0xdd, b""),
            (0xde, b"FALCON"),
            (0xdf, b"FALCON"),
            (0xdb, &[&b"FALCON"[..], &[1; 123]].concat()),
            (0xdb, &[&b"\x04FALCON"[..], &[1; 58]].concat()),
            (0xdb, &[&[0][..], &[1; 64], b"FALCON"].concat()),
            (0xdb, &[&[0][..], &[1; 63]].concat()),
            (0xc4, &[&b"\x20\x06"[..], &[0; 15], b"FALCON"].concat()),
            (0xc4, &[&b"\x04\x06"[..], &[0; 15], b"FALCON"].concat()),
            (0xc4, &[&b"\0\x05"[..], &[0; 15], b"FALCON"].concat()),
            (0xc4, &[&b"\0\xff\xff"[..], &[0; 14], &[1; 510]].concat()),
        ] {
            assert_removed(
                &head,
                &segment(marker, payload),
                &tail,
                "JPEG invalid segment",
            );
        }
    }

    #[test]
    fn jpeg_reports_a_frame_or_a_scan_with_a_wrong_shape() {
        let head = [b"\xff\xd8", JFIF].concat();
        let tail = scans(0xc0);
        for (marker, payload) in [
            (0xc1, b"\x08\0\x01\0\x01\x01FALCON".as_slice()),
            (0xc1, b"\x08\0\x01\0\x01\x02FALCON"),
            (0xda, b"\x01FALCON"),
            (0xda, b"\x02FALCON!"),
            (0xc1, &[&b"SECRET"[..], &[1, 0x11, 0].repeat(84)].concat()),
            (0xc0, b"\x0c\0\x01\0\x01\x01\x01\x11\0"),
            (0xc2, b"\x10\0\x01\0\x01\x01\x01\x11\0"),
            (0xc3, b"\x01\0\x01\0\x01\x01\x01\x11\0"),
            (0xc0, b"\x08\0\x01\0\0\x01\x01\x11\0"),
            (0xda, b"\x01\x01\0ABC"),
            (0xda, b"\x01\x01\0\x02\x01\0"),
            (0xda, b"\x01\x01\0\0\x40\0"),
            (0xda, b"\x01\x01\0\x01\x3f\xe0"),
            (0xda, b"\x01\x01\0\x01\x3f\x0e"),
        ] {
            let image = [&head, segment(marker, payload).as_slice(), &tail].concat();
            assert_eq!(image_metadata_leaks(&image), ["JPEG invalid segment"]);
        }
    }

    #[test]
    fn jpeg_keeps_each_valid_table() {
        let quantization = [&[0x03][..], &[7; 64], &[0x12], &[1; 128]].concat();
        let huffman = [
            &b"\x13\0\x02"[..],
            &[0; 14],
            b"\x01\x02\0\x01",
            &[0; 15],
            b"\0",
        ]
        .concat();
        let image = [
            &[b"\xff\xd8", JFIF].concat()[..],
            &segment(0xdb, &quantization),
            &segment(0xc4, &huffman),
            &scans(0xc2),
        ];
        assert_clean(&image.concat());
    }

    #[test]
    fn jpeg_keeps_each_valid_frame_and_scan() {
        for (frame, precision, range) in [
            (0xc0, 8, [0, 63, 0]),
            (0xc1, 8, [0, 63, 0]),
            (0xc1, 12, [0, 63, 0]),
            (0xc2, 12, [1, 5, 0x21]),
            (0xc2, 8, [0, 0, 0xd]),
            (0xc3, 2, [1, 0, 0]),
            (0xc3, 16, [7, 0, 3]),
        ] {
            let sof = segment(frame, &[precision, 0, 0, 0, 8, 1, 1, 0x11, 0]);
            let sos = segment(0xda, &[&[1, 1, 0][..], &range].concat());
            assert_clean(&[b"\xff\xd8", JFIF, &sof, &sos, b"\x12\xff\xd9"].concat());
        }
    }

    #[test]
    fn jpeg_removes_each_other_application_segment() {
        let head = b"\xff\xd8";
        let tail = scans(0xc0);
        for (marker, payload, leak) in [
            (0xe0, b"FALCON".as_slice(), "JPEG APP0 metadata segment"),
            (0xe0, b"JFXX\0\x10FALCON", "JPEG APP0 metadata segment"),
            (
                0xe0,
                b"JFIF\0\x01\x02\0\0\x01\0\x01\x01\x02FALCON",
                "JPEG APP0 metadata segment",
            ),
            (
                0xe0,
                b"JFIF\0\x01\x02\0\0\x01\0\x01\0\0FALCON",
                "JPEG APP0 metadata segment",
            ),
            (
                0xe0,
                b"JFIF\0\x01\x02\0\0\x01\0\x01\x01\0",
                "JPEG APP0 metadata segment",
            ),
            (0xe0, b"JFIF\0FALCON\0\0\0", "JPEG APP0 metadata segment"),
            (
                0xe0,
                b"JFIF\0\x01F\x01\0\x48\0\x48\0\0",
                "JPEG APP0 metadata segment",
            ),
            (
                0xe0,
                b"JFIF\0\x01\x02\x01\0\0\0\x48\0\0",
                "JPEG APP0 metadata segment",
            ),
            (
                0xe0,
                b"JFIF\0\x01\x02\x01\0\x48\0\0\0\0",
                "JPEG APP0 metadata segment",
            ),
            (
                0xe0,
                b"JFIF\0\x01\x02\0FALC\0\0",
                "JPEG APP0 metadata segment",
            ),
            (
                0xe2,
                b"ICC_PROFILE\0\x01\x01FALCON",
                "JPEG APP2 metadata segment",
            ),
            (0xe2, b"FALCON", "JPEG APP2 metadata segment"),
            (0xee, b"AdobeFALCON\x02", "JPEG APP14 metadata segment"),
            (
                0xee,
                b"Adobe\0\x64\x80\0\0\0\x02FALCON",
                "JPEG APP14 metadata segment",
            ),
            (0xf0, b"FALCON", "JPEG extension segment"),
            (0xfe, b"FALCON", "JPEG COM comment segment"),
        ] {
            assert_removed(head, &segment(marker, payload), &tail, leak);
        }
    }

    #[test]
    fn gif_keeps_only_frames_and_the_loop_count() {
        let tail = [GIF_FRAME, GIF_FRAME, b"\x3b"].concat();
        let loops = [
            b"\x21\xff\x0bNETSCAPE2.0\x03\x01\0\0\0".as_slice(),
            b"\x21\xff\x0bANIMEXTS1.0\x03\x01\x05\0\0",
        ];
        for count in loops {
            assert_trailing_bytes_removed(
                &[GIF_HEADER, count, &tail].concat(),
                "GIF trailing data",
            );
        }
        let head = [GIF_HEADER, loops[0]].concat();
        for (part, leak) in [
            (
                b"\x21\xff\x0bXMP DataXMP\x06FALCON\0".as_slice(),
                "GIF application extension",
            ),
            (
                b"\x21\xff\x0bFALCONAPP10\x03\x01\0\0\0",
                "GIF application extension",
            ),
            (
                b"\x21\xff\x0bNETSCAPE2.0\x03\x01\0\0\x06FALCON\0",
                "GIF application extension",
            ),
            (
                b"\x21\xff\x0bNETSCAPE2.0\x06FALCON\0",
                "GIF application extension",
            ),
            (
                b"\x21\x01\x0c\0\0\0\0\x01\0\x01\0\x08\x08\x01\0\x06FALCON\0",
                "GIF plain text extension",
            ),
            (
                b"\x21\xf9\x04\0\0\0\0\x06FALCON\0",
                "GIF graphic control extension",
            ),
            (b"\x21\xf9\x06FALCON\0", "GIF graphic control extension"),
            (b"\x21\xf9\x04FALC\0", "GIF graphic control extension"),
            (b"\x21\x02\x06FALCON\0", "GIF unknown extension"),
            (b"\x21\xfe\x06FALCON\0", "GIF comment extension"),
        ] {
            assert_removed(&head, part, &tail, leak);
        }
        for cut in [b"\x21\xfe\x09FALCON".as_slice(), b"\x21\x01\x09FALCON"] {
            let image = [GIF_HEADER, cut].concat();
            assert_eq!(image_metadata_leaks(&image).len(), 1);
            assert_eq!(scrub_image_metadata(&image), None);
        }
    }

    #[test]
    fn png_keeps_the_chunks_that_set_pixels() {
        let tail = png_tail();
        for (depth, color, display) in [
            (1, 0, vec![chunk(b"tRNS", &[0, 1]), chunk(b"bKGD", &[0, 0])]),
            (
                16,
                0,
                vec![chunk(b"sBIT", &[12]), chunk(b"tRNS", b"\xff\xff")],
            ),
            (
                8,
                2,
                vec![
                    chunk(b"gAMA", &45_455_u32.to_be_bytes()),
                    chunk(b"cHRM", &31_270_u32.to_be_bytes().repeat(8)),
                    chunk(b"sRGB", &[3]),
                    chunk(b"cICP", &[12, 13, 0, 1]),
                    chunk(b"sBIT", &[5, 6, 5]),
                    chunk(b"tRNS", &[0, 255, 0, 0, 0, 7]),
                    chunk(b"bKGD", &[0, 1, 0, 2, 0, 3]),
                    chunk(b"pHYs", &[0, 0, 0x2e, 0x23, 0, 0, 0x2e, 0x23, 1]),
                ],
            ),
            (
                8,
                3,
                vec![
                    chunk(b"sBIT", &[8, 8, 8]),
                    chunk(b"PLTE", &[7; 768]),
                    chunk(b"tRNS", &[9; 256]),
                    chunk(b"bKGD", &[255]),
                ],
            ),
            (2, 3, vec![chunk(b"PLTE", &[7; 6]), chunk(b"tRNS", &[0])]),
            (8, 4, vec![chunk(b"sBIT", &[8, 8]), chunk(b"bKGD", &[0, 9])]),
            (
                16,
                6,
                vec![
                    chunk(b"cICP", &[9, 16, 0, 0]),
                    chunk(b"sBIT", &[16, 16, 16, 1]),
                    chunk(b"bKGD", &[0xff; 6]),
                ],
            ),
        ] {
            let image = [&png_header(depth, color), &display.concat(), &tail]
                .map(Vec::as_slice)
                .concat();
            assert_trailing_bytes_removed(&image, "PNG trailing data");
        }
    }

    #[test]
    fn png_removes_each_chunk_with_a_wrong_shape() {
        let tail = png_tail();
        let number = |value: u32| value.to_be_bytes().to_vec();
        let text = b"FALCON".repeat(128);
        for (depth, color, kind, data) in [
            (8, 6, b"tEXt", text.clone()),
            (8, 6, b"zTXt", text.clone()),
            (8, 6, b"iTXt", text.clone()),
            (8, 6, b"eXIf", text.clone()),
            (8, 6, b"tIME", text.clone()),
            (8, 6, b"iCCP", text.clone()),
            (8, 6, b"sPLT", text.clone()),
            (8, 6, b"prVt", text.clone()),
            (8, 0, b"PLTE", text[..6].to_vec()),
            (8, 2, b"PLTE", text.clone()),
            (8, 6, b"PLTE", text.clone()),
            (8, 3, b"PLTE", vec![]),
            (8, 3, b"PLTE", text[..7].to_vec()),
            (1, 3, b"PLTE", text[..9].to_vec()),
            (8, 0, b"tRNS", text[..6].to_vec()),
            (8, 0, b"tRNS", text[..2].to_vec()),
            (8, 2, b"tRNS", text[..6].to_vec()),
            (8, 2, b"tRNS", text[..256].to_vec()),
            (8, 3, b"tRNS", text[..6].to_vec()),
            (8, 4, b"tRNS", vec![0, 1]),
            (8, 6, b"tRNS", text[..256].to_vec()),
            (8, 0, b"bKGD", vec![1]),
            (8, 2, b"bKGD", text[..6].to_vec()),
            (8, 3, b"bKGD", vec![0]),
            (8, 4, b"bKGD", text[..6].to_vec()),
            (8, 6, b"bKGD", text[..12].to_vec()),
            (8, 6, b"sRGB", text[..4].to_vec()),
            (8, 6, b"sRGB", vec![4]),
            (8, 6, b"sRGB", vec![]),
            (8, 0, b"sBIT", vec![8, 8, 8]),
            (8, 2, b"sBIT", vec![8, 8, 9]),
            (8, 4, b"sBIT", vec![0, 8]),
            (8, 6, b"sBIT", text[..4].to_vec()),
            (8, 6, b"cICP", text[..4].to_vec()),
            (8, 6, b"cICP", vec![12, 13, 0]),
            (8, 6, b"cICP", vec![23, 13, 0, 1]),
            (8, 6, b"cICP", vec![12, 19, 0, 1]),
            (8, 6, b"cICP", vec![12, 13, 1, 1]),
            (8, 6, b"cICP", vec![12, 13, 0, 2]),
            (8, 6, b"gAMA", text[..4].to_vec()),
            (8, 6, b"gAMA", number(0)),
            (8, 6, b"gAMA", number(1_000_001)),
            (8, 6, b"cHRM", text[..32].to_vec()),
            (8, 6, b"cHRM", number(100_001).repeat(8)),
            (8, 6, b"pHYs", text[..9].to_vec()),
            (8, 6, b"pHYs", b"\0\0\x2e\x23\0\0\x2e\x23F".to_vec()),
            (8, 6, b"pHYs", b"\0FAL\0CON\x01".to_vec()),
            (8, 6, b"acTL", b"\0FAL\0CON".to_vec()),
            (8, 6, b"acTL", b"\0\0\0\x01\0\0\0\0".to_vec()),
            (8, 6, b"fcTL", text[..26].to_vec()),
        ] {
            let head = png_header(depth, color);
            let leak = format!("PNG {} metadata chunk", String::from_utf8_lossy(kind));
            assert_removed(&head, &chunk(kind, &data), &tail, &leak);
        }
        let head = [png_header(8, 3), chunk(b"PLTE", &[7; 6])].concat();
        for (kind, data) in [(b"tRNS", text[..6].to_vec()), (b"bKGD", vec![2])] {
            let leak = format!("PNG {} metadata chunk", String::from_utf8_lossy(kind));
            assert_removed(&head, &chunk(kind, &data), &tail, &leak);
        }
    }

    #[test]
    fn png_removes_a_second_chunk_and_a_chunk_after_the_pixels() {
        let palette = chunk(b"PLTE", &[7; 6]);
        for (color, before, part, leak) in [
            (3, [].as_slice(), &palette, "PNG PLTE metadata chunk"),
            (
                3,
                &palette,
                &chunk(b"tRNS", &[9; 2]),
                "PNG tRNS metadata chunk",
            ),
            (
                2,
                &[],
                &chunk(b"gAMA", &[0, 0, 1, 0]),
                "PNG gAMA metadata chunk",
            ),
        ] {
            let head = [&png_header(8, color), before].concat();
            assert_removed(&[&head, part.as_slice()].concat(), part, &png_tail(), leak);
            let pixels = [head, chunk(b"IDAT", b"data")].concat();
            assert_removed(&pixels, part, &chunk(b"IEND", b""), leak);
        }
    }

    #[test]
    fn png_keeps_animation_frames_only_after_a_valid_animation_header() {
        let head = png_header(8, 6);
        let animation = chunk(b"acTL", &[0, 0, 0, 2, 0, 0, 0, 0]);
        let first = frame_control(0, [4, 4, 0, 0], [0, 0]);
        let pixels = chunk(b"IDAT", b"data");
        let second = frame_control(1, [2, 3, 2, 1], [2, 1]);
        let frame = chunk(b"fdAT", b"\0\0\0\x02data");
        let end = chunk(b"IEND", b"");
        let animated = [&head, &animation, &first, &pixels, &second, &frame, &end];
        assert_trailing_bytes_removed(&animated.map(Vec::as_slice).concat(), "PNG trailing data");

        let text = chunk(
            b"fdAT",
            &[b"\0\0\0\x01", b"FALCON".repeat(16).as_slice()].concat(),
        );
        let still = [head.as_slice(), &pixels].concat();
        assert_removed(&still, &text, &end, "PNG fdAT metadata chunk");
        assert_removed(&head, &first, &png_tail(), "PNG fcTL metadata chunk");
        assert_removed(&still, &animation, &end, "PNG acTL metadata chunk");

        let head = [head, animation].concat();
        let early = chunk(b"fdAT", b"\0\0\0\0FALCON");
        assert_removed(&head, &early, &png_tail(), "PNG fdAT metadata chunk");
        let pixels = [&head, &first, &pixels].map(Vec::as_slice).concat();
        for data in [b"\0\0\x01".as_slice(), b"FALCON"] {
            let part = chunk(b"fdAT", data);
            assert_removed(&pixels, &part, &end, "PNG fdAT metadata chunk");
        }
        let smuggled = chunk(b"fcTL", &[[0; 20].as_slice(), b"FALCON"].concat());
        for part in [
            smuggled,
            frame_control(1, [0, 1, 0, 0], [0, 0]),
            frame_control(1, [1, 0, 0, 0], [0, 0]),
            frame_control(1, [4, 4, 1, 0], [0, 0]),
            frame_control(1, [4, 4, 0, 1], [0, 0]),
            frame_control(1, [4, 4, 0, 0], [3, 0]),
            frame_control(1, [4, 4, 0, 0], [0, 2]),
            frame_control(9, [4, 4, 0, 0], [0, 0]),
        ] {
            assert_removed(&pixels, &part, &end, "PNG fcTL metadata chunk");
        }
    }

    #[test]
    fn png_reports_a_wrong_header_and_a_wrong_end() {
        let pixels = chunk(b"IDAT", b"data");
        for (header, end, leak) in [
            (
                chunk(b"IHDR", b"\0\0\0\x04\0\0\0\x04\x08\x06\0\0\0FALCON"),
                chunk(b"IEND", b""),
                "PNG IHDR metadata chunk",
            ),
            (
                chunk(b"IHDR", b"\0\0\0\x04\0\0\0\x04\x08\x06\0\0\0"),
                chunk(b"IEND", b"FALCON"),
                "PNG IEND metadata chunk",
            ),
        ] {
            let image = [PNG_SIGNATURE, &header, &pixels, &end].concat();
            assert!(image_metadata_leaks(&image).contains(&leak.to_owned()));
            assert_eq!(scrub_image_metadata(&image), None);
        }
    }
}
