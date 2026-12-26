use weavon_archive::media::image_size_and_mime;
use weavon_core::shared::IntoText as _;

use super::*;

impl Renderer<'_> {
    pub(super) fn image(&mut self, attr: &Attr, url: &str) -> String {
        if !self.characters.iter().any(String::is_empty) {
            self.characters.push(String::new());
        }
        let object = attr.get("object-style").map_or_else(String::new, |style| {
            if !self.objects.iter().any(|o| o == style) {
                self.objects.push(style.to_owned());
            }
            weavon_data::concat3(" AppliedObjectStyle=\"ObjectStyle/", &(xml(style)), "\"")
        });
        let (width, height) = match crate::resource::fetch(url, self.context) {
            Ok(bytes) => {
                let (size, mime) = image_size_and_mime(&bytes, Some(url));
                let size = size.map(|(w, h)| (f64::from(w), f64::from(h)));
                let size = if mime == Some("image/svg+xml") {
                    svg_size(&bytes, &self.context.conversion_limits())
                        .or_else(|| size.map(|(w, h)| (w * 0.75, h * 0.75)))
                } else {
                    size
                };
                let (w, h) = size.unwrap_or_else(|| {
                    self.context.report(LogMessage::CouldNotDetermineImageSize(
                        weavon_core::shared::text_from(url),
                        weavon_core::shared::text_from("could not determine image type"),
                    ));
                    (300.0, 200.0)
                });
                match mime {
                    Some("image/jpeg") => jpeg_point_size(&bytes, w, h),
                    Some("image/png") => png_point_size(&bytes, w, h),
                    _ => (w, h),
                }
            }
            Err(error) => {
                let message = match &*error.0 {
                    weavon_core::Error::ResourceNotFound(name) => {
                        LogMessage::resource_not_found(url, name)
                    }
                    weavon_core::Error::Http {
                        url: err_url,
                        message,
                    } => LogMessage::http_error(url, err_url, message),
                    _ => {
                        LogMessage::CouldNotFetchResource(url.into_text(), error.to_string().into())
                    }
                };
                self.context.report(message);
                (300.0, 200.0)
            }
        };
        let dpi = self.options.dpi.max(1) as f64;
        let dims = |name: &str| {
            attr.get(name)
                .and_then(|text| {
                    if let Some(inches) = text.strip_suffix("in") {
                        weavon_data::parse_f64(inches).map(|inches| inches * 72.0)
                    } else {
                        text.strip_suffix("px")
                            .unwrap_or(text)
                            .parse::<f64>()
                            .ok()
                            .map(|pixels| pixels * 72.0 / dpi)
                    }
                })
                .filter(|dim| dim.is_finite() && *dim > 0.0)
        };
        let w = width.max(1.0);
        let h = height.max(1.0);
        let x = w / 2.0;
        let y = h / 2.0;
        let sx = dims("width").map(|dim| dim / w);
        let sy = dims("height").map(|dim| dim / h);
        let scale_x = sx.or(sy).unwrap_or(1.0);
        let scale_y = sy.or(sx).unwrap_or(1.0);
        let points = [(-x, -y), (-x, y), (x, y), (x, -y)].map(|(px, py)| {
            let point = weavon_data::concat3(&short_number(px), " ", &short_number(py));
            fill(
                "\n              <PathPointType Anchor=\"{}\" LeftDirection=\"{}\" RightDirection=\"{}\" />",
                &[&point, &point, &point],
            )
        });
        let (contents, link) = if let Some((_, encoded)) = url
            .strip_prefix("data:")
            .and_then(|data| data.split_once(";base64,"))
        {
            let encoded = encoded.replace("]]>", "]]]]><![CDATA[>");
            (
                fill(
                    "\n          <Contents>\n            <![CDATA[{}]]>\n          </Contents>",
                    &[&encoded],
                ),
                String::new(),
            )
        } else {
            let scheme = if url.contains("://") { "" } else { "file:" };
            (
                String::new(),
                fill(
                    "\n        <Link Self=\"ueb\" LinkResourceURI=\"{}{}\" />",
                    &[scheme, &xml(url)],
                ),
            )
        };
        let (x, y) = (short_number(x), short_number(y));
        let (across, down) = (short_number(scale_x), short_number(scale_y));
        fill(
            "  <CharacterStyleRange AppliedCharacterStyle=\"{}\">\n    <Rectangle Self=\"uec\" StrokeWeight=\"0\" ItemTransform=\"{} 0 0 {} {} -{}\"{}>\n      <Properties>\n        <PathGeometry>\n          <GeometryPathType PathOpen=\"false\">\n            <PathPointArray>{}\n            </PathPointArray>\n          </GeometryPathType>\n        </PathGeometry>\n      </Properties>\n      <Image Self=\"ue6\" ItemTransform=\"{} 0 0 {} -{} -{}\">\n        <Properties>\n          <Profile type=\"string\">\n            $ID/Embedded\n          </Profile>\n          <GraphicBounds Left=\"0\" Top=\"0\" Right=\"{}\" Bottom=\"{}\" />{}\n        </Properties>{}\n      </Image>\n    </Rectangle>\n  </CharacterStyleRange>",
            &[
                NORMAL,
                &across,
                &down,
                &x,
                &y,
                &object,
                &points.concat(),
                &across,
                &down,
                &x,
                &y,
                &short_number(w / scale_x),
                &short_number(h / scale_y),
                &contents,
                &link,
            ],
        )
    }
}

fn jpeg_point_size(bytes: &[u8], width: f64, height: f64) -> (f64, f64) {
    let Some(header) = bytes.get(2..18) else {
        return (width, height);
    };
    if !header.starts_with(&[0xff, 0xe0]) || header.get(4..9) != Some(b"JFIF\0") {
        return (width, height);
    }
    let (numerator, denominator) = match header[11] {
        1 => (1u64, 1u64),
        2 => (254, 100),
        _ => return (width, height),
    };
    let x = u64::from(u16::from_be_bytes([header[12], header[13]])) * numerator / denominator;
    let y = u64::from(u16::from_be_bytes([header[14], header[15]])) * numerator / denominator;
    if x == 0 || y == 0 {
        (width, height)
    } else {
        (width * 72.0 / x as f64, height * 72.0 / y as f64)
    }
}

fn png_point_size(bytes: &[u8], width: f64, height: f64) -> (f64, f64) {
    let Some(mut chunks) = bytes.strip_prefix(&[137, b'P', b'N', b'G', 13, 10, 26, 10]) else {
        return (width, height);
    };
    while let Some([l1, l2, l3, l4, k1, k2, k3, k4]) = chunks.get(..8) {
        let length = u32::from_be_bytes([*l1, *l2, *l3, *l4]) as usize;
        let kind = [*k1, *k2, *k3, *k4];
        if &kind == b"pHYs" && length == 9 {
            if let Some([x1, x2, x3, x4, y1, y2, y3, y4, 1]) = chunks.get(8..17) {
                let x = png_dpi_from_ppm(u32::from_be_bytes([*x1, *x2, *x3, *x4]));
                let y = png_dpi_from_ppm(u32::from_be_bytes([*y1, *y2, *y3, *y4]));
                if x > 0 && y > 0 {
                    return (width * 72.0 / x as f64, height * 72.0 / y as f64);
                }
            }
            return (width, height);
        }
        if &kind == b"IDAT" {
            return (width, height);
        }
        let Some(next) = length.checked_add(12).and_then(|step| chunks.get(step..)) else {
            return (width, height);
        };
        chunks = next;
    }
    (width, height)
}

fn png_dpi_from_ppm(ppm: u32) -> u64 {
    let scaled = u64::from(ppm) * 254;
    let q = scaled / 10_000;
    let r = scaled % 10_000;
    if r > 5_000 || (r == 5_000 && q % 2 == 1) {
        q + 1
    } else {
        q
    }
}

fn svg_size(bytes: &[u8], limits: &weavon_core::ConversionLimits) -> Option<(f64, f64)> {
    use weavon_archive::xml::{XmlLimits, XmlOptions, parse};
    let text = std::str::from_utf8(bytes).ok()?;
    let limits = XmlLimits::from_conversion_limits(limits);
    let root = parse(text, &limits, XmlOptions::default()).ok()?.root;
    let pixels = |value: &str| {
        let (number, factor) = if let Some(value) = value.strip_suffix("pt") {
            (value, 1.0)
        } else if let Some(value) = value.strip_suffix("in") {
            (value, 72.0)
        } else if let Some(value) = value.strip_suffix("mm") {
            (value, 72.0 / 25.4)
        } else {
            (value.strip_suffix("px").unwrap_or(value), 0.75)
        };
        number
            .parse::<f64>()
            .ok()
            .map(|n| (n * factor / 0.75).floor() * 0.75)
            .filter(|n| n.is_finite() && *n > 0.0)
    };
    let view_box = root.attr_unqualified("viewBox").and_then(|value| {
        let mut fields = value
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|s| !s.is_empty())
            .skip(2);
        Some((pixels(fields.next()?)?, pixels(fields.next()?)?))
    });
    let width = root.attr_unqualified("width").and_then(pixels);
    let height = root.attr_unqualified("height").and_then(pixels);
    match (width, height) {
        (Some(w), Some(h)) => Some((w, h)),
        _ => view_box,
    }
}

fn short_number(value: f64) -> String {
    format!("{value:.5}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .into()
}
