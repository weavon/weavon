use std::borrow::Cow;
use std::path::Path;

use crate::CrateResult as Result;
use weavon_archive::image::{ImageType, image_size, image_type};
use weavon_archive::media::{
    OCTET_STREAM, base64_encode, decode_data_uri, extension_for_mime, image_size_and_mime,
};
use weavon_archive::mime;
use weavon_archive::xml::{self, XmlLimits, XmlOptions};
use weavon_ast::json::show_double;
use weavon_ast::{Attr, Inline, MathType, Target};
use weavon_core::shared::{Dimension, Unit, show_fixed, stringify};
use weavon_core::{Context, LogMessage};
use weavon_layout::{Doc, text};

use super::document_parts::{OOO, XLINK, XML};
use super::{Format, Renderer, attribute, escaped, span};
use crate::ns::{self, OFFICE};

impl Renderer<'_> {
    pub(super) fn formula(&mut self, kind: MathType, math: String) -> Result<Doc> {
        let is_inline = kind == MathType::InlineMath;
        let style = if is_inline { "fr1" } else { "fr2" };
        let anchor = if is_inline { "as-char" } else { "paragraph" };
        let object = if self.format == Format::Fodt {
            weavon_data::concat3("<draw:object>", &math, "</draw:object>")
        } else {
            let mut index = self.resources.next_index;
            let path = loop {
                let path = weavon_data::prefix_u64("Formula-", (index) as u64);
                if !self
                    .resources
                    .contains(&weavon_data::concat2(&path, "/content.xml"))
                    && !self
                        .resources
                        .contains(&weavon_data::concat2(&path, "/settings.xml"))
                {
                    break path;
                }
                index += 1;
            };
            let content = weavon_data::concat3("<?xml version='1.0' ?>\n", &math, "\n");
            let settings = weavon_data::concat_slices(&[
                XML,
                "<office:document-settings xmlns:office=\"",
                OFFICE,
                "\" xmlns:xlink=\"",
                XLINK,
                "\" xmlns:config=\"",
                ns::CONFIG,
                "\" xmlns:ooo=\"",
                OOO,
                "\" office:version=\"1.3\">\n  <office:settings><config:config-item-set config:name=\"ooo:configuration-settings\"><config:config-item config:name=\"IsTextMode\" config:type=\"boolean\">",
                if is_inline { "true" } else { "false" },
                "</config:config-item></config:config-item-set></office:settings>\n</office:document-settings>",
            ]);
            self.resources.charge(
                self.context,
                content.len().saturating_add(settings.len()),
                2,
            )?;
            self.resources.add(
                weavon_data::concat2(&path, "/content.xml"),
                "application/xml",
                content.into_bytes(),
            );
            self.resources.add(
                weavon_data::concat2(&path, "/settings.xml"),
                "application/xml",
                settings.into_bytes(),
            );
            self.resources.next_index = index + 2;
            weavon_data::concat3(
                "<draw:object xlink:href=\"",
                &path,
                "/\" xlink:type=\"simple\" xlink:show=\"embed\" xlink:actuate=\"onLoad\" />",
            )
        };
        Ok(text(weavon_data::concat_slices(&[
            "<draw:frame draw:style-name=\"",
            style,
            "\" text:anchor-type=\"",
            anchor,
            "\">",
            &object,
            "</draw:frame>",
        ])))
    }

    pub(super) fn href<'a>(&self, url: &'a str) -> Cow<'a, str> {
        if self.format != Format::Odt {
            return Cow::Borrowed(url);
        }
        let path = url.split(['?', '#']).next().unwrap_or_default();
        if path.is_empty()
            || path
                .split('/')
                .next()
                .is_some_and(|part| part.contains(':'))
            || !valid_uri_reference(url)
        {
            return Cow::Borrowed(url);
        }
        let prefix = path.strip_prefix("//").map_or(0, |rest| {
            rest.find('/').map_or(path.len(), |index| index + 2)
        });
        if prefix == path.len() {
            return Cow::Borrowed(url);
        }
        let (authority, rest) = url.split_at(prefix);
        Cow::Owned(weavon_data::concat3(authority, "../", rest))
    }

    pub(super) fn image(
        &mut self,
        attr: &Attr,
        alt: &[Inline],
        target: &Target,
        depth: usize,
    ) -> Result<Doc> {
        self.image_count += 1;
        let mut width = attr.get("width").map(str::to_owned);
        let mut height = attr.get("height").map(str::to_owned);
        let mut relative = None;
        let mut reference = self.href(&target.url).into_owned();
        let mut embedded = None;
        if self.format != Format::Fragment {
            match fetch(self.context, &target.url) {
                FetchOutcome::Found(bytes, mime, mime_src) => {
                    let (size, detected) = image_size_and_mime(&bytes, Some(&mime_src));
                    let svg = image_type(&bytes) == Some(ImageType::Svg);
                    let dpi = self.options.dpi.max(1);
                    let size = if svg {
                        odt_svg_size(
                            &bytes,
                            &XmlLimits::from_conversion_limits(&self.context.conversion_limits()),
                            u32::try_from(dpi).unwrap_or(u32::MAX),
                        )
                    } else {
                        size.or_else(|| {
                            image_size(&bytes, 96)
                                .ok()
                                .map(|size| (size.width, size.height))
                        })
                    };
                    let size = size.filter(|&(w, h)| w > 0 && h > 0);
                    let native = self.context.compat_mode().is_native();
                    // <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> takes the stored type, or the extension of
                    // a local file, and never the bytes.
                    let mime = if native { detected } else { None }
                        .map(str::to_owned)
                        .or_else(|| mime.map(weavon_ast::Text::into_string))
                        .or_else(|| {
                            (!native)
                                .then(|| mime::by_path(&mime_src))
                                .flatten()
                                .map(str::to_owned)
                        })
                        .unwrap_or_else(|| OCTET_STREAM.into());
                    if let Some((w, h)) = size {
                        // <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> measures an SVG image at `--dpi`.
                        let (x_dpi, y_dpi) = if svg {
                            (dpi as f64, dpi as f64)
                        } else {
                            image_density(&bytes).unwrap_or((72.0, 72.0))
                        };
                        let natural = (
                            (f64::from(w) * 72.0 / x_dpi).max(1.0),
                            (f64::from(h) * 72.0 / y_dpi).max(1.0),
                        );
                        (width, height, relative) = frame_size(
                            width.as_deref(),
                            height.as_deref(),
                            natural,
                            dpi as f64,
                            self.resources.text_width.unwrap_or(DEFAULT_TEXT_WIDTH),
                        );
                    } else {
                        let reason = if svg {
                            "could not determine SVG size".to_owned()
                        } else {
                            image_size(&bytes, 96).err().map_or_else(
                                || "could not determine image size".into(),
                                |error| error.to_string(),
                            )
                        };
                        self.context.report(LogMessage::CouldNotDetermineImageSize(
                            target.url.clone(),
                            weavon_core::shared::text_owned(reason),
                        ));
                        width = width.filter(|raw| Dimension::parse_finite(raw).is_some());
                        height = height.filter(|raw| Dimension::parse_finite(raw).is_some());
                        width.get_or_insert_with(|| "100.0pt".into());
                        height.get_or_insert_with(|| "100.0pt".into());
                    }
                    if !self.options.link_images && self.format == Format::Fodt {
                        let encoded_size = bytes.len().saturating_add(2) / 3 * 4;
                        self.resources.charge(self.context, encoded_size, 0)?;
                        embedded = Some(weavon_data::concat5(
                            "<draw:image draw:mime-type=\"",
                            &escaped(&mime),
                            "\"><office:binary-data>",
                            &base64_encode(&bytes),
                            "</office:binary-data></draw:image>",
                        ));
                    } else if !self.options.link_images {
                        let preferred = (!native)
                            .then(|| mime::preferred_extension(&mime))
                            .flatten();
                        let extension = preferred
                            .or_else(|| extension_for_mime(&mime))
                            .unwrap_or("bin");
                        loop {
                            let index = self.resources.next_index;
                            self.resources.next_index += 1;
                            reference = weavon_data::concat4(
                                "Pictures/",
                                &weavon_data::usize_str(index),
                                ".",
                                extension,
                            );
                            if !self.resources.contains(&reference) {
                                break;
                            }
                        }
                        self.resources.charge(self.context, bytes.len(), 1)?;
                        self.resources.add(reference.clone(), mime, bytes);
                    }
                }
                FetchOutcome::NotFound(name) => {
                    self.context
                        .report(LogMessage::resource_not_found(&target.url, &name));
                    return Ok(if alt.is_empty() {
                        Doc::default()
                    } else {
                        span("Emphasis", self.inlines(alt, depth + 1)?)
                    });
                }
                FetchOutcome::InvalidScheme => {
                    self.context.report(LogMessage::http_error(
                        &target.url,
                        &target.url,
                        &weavon_core::invalid_scheme_message(&target.url),
                    ));
                    return Ok(if alt.is_empty() {
                        Doc::default()
                    } else {
                        span("Emphasis", self.inlines(alt, depth + 1)?)
                    });
                }
            }
        }
        let mut image = embedded.unwrap_or_else(|| {
            weavon_data::concat3(
                "<draw:image xlink:href=\"",
                &(escaped(&reference)),
                "\" xlink:type=\"simple\" xlink:show=\"embed\" xlink:actuate=\"onLoad\" />",
            )
        });
        let description = stringify(alt);
        if self.context.compat_mode().is_native() && crate::has_visible_text(&description) {
            let description = escaped(&description);
            image.push_str(&weavon_data::concat3(
                "<svg:desc>",
                &description,
                "</svg:desc>",
            ));
        }
        let mut attrs = weavon_data::wrap_u64(
            "draw:name=\"img",
            (self.image_count) as u64,
            "\" text:anchor-type=\"as-char\"",
        );
        if let Some((rel_width, rel_height)) = relative {
            attrs.push_str(&attribute("style:rel-width", &rel_width));
            attrs.push_str(&attribute("style:rel-height", &rel_height));
        }
        if let Some(width) = width {
            attrs.push_str(&attribute("svg:width", &width));
        }
        if let Some(height) = height {
            attrs.push_str(&attribute("svg:height", &height));
        }
        Ok(text(weavon_data::concat5(
            "<draw:frame ",
            &attrs,
            ">",
            &image,
            "</draw:frame>",
        )))
    }
}

/// A length of an image `width` or `height` attribute.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Length {
    /// A length in inches.
    Inches(f64),
    /// A percentage of the text width.
    Percent(f64),
}

impl Length {
    /// Parses a length as <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> does. A number without a unit counts
    /// whole pixels. Returns None for other text, for example `.5in`,
    /// `1e8in` or `5ex`, and for a length that is not a finite number of
    /// inches.
    fn parse(text: &str, dpi: f64) -> Option<Length> {
        let length = match Dimension::parse_finite(text)? {
            Dimension::Pixel(digits) => Length::Inches(weavon_data::parse_f64(&digits)? / dpi),
            Dimension::Length(value, unit) => match unit {
                Unit::Centimeter => Length::Inches(value * 0.393_700_787_4),
                Unit::Millimeter => Length::Inches(value * 0.039_370_078_74),
                Unit::Inch => Length::Inches(value),
                Unit::Point => Length::Inches(value / 72.0),
                Unit::Pica => Length::Inches(value / 6.0),
                Unit::Em => Length::Inches(value * 0.171_875),
                Unit::Percent => Length::Percent(value),
            },
        };
        let (Length::Inches(number) | Length::Percent(number)) = length;
        number.is_finite().then_some(length)
    }

    /// Returns the length in inches. A percentage counts against the text
    /// width `text_width` in inches.
    fn inches(self, text_width: f64) -> f64 {
        match self {
            Length::Inches(inches) => inches,
            Length::Percent(percent) => percent / 100.0 * text_width,
        }
    }
}

/// The text width in inches of the default reference document: a letter
/// page of 8.5 inches with margins of 1 inch.
pub(super) const DEFAULT_TEXT_WIDTH: f64 = 6.5;

/// The text width of a reference `styles.xml` without a valid page width:
/// 420 points, as <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> gives.
const FALLBACK_TEXT_WIDTH: f64 = 420.0 / 72.0;

/// The text width in inches of the first page layout of a reference
/// `styles.xml`, as <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> computes it: `fo:page-width` less
/// `fo:margin-left` and `fo:margin-right`. A missing margin counts as 0.
pub(super) fn text_width(styles: &[u8], context: &Context) -> f64 {
    let inches = |element: &xml::XmlElement, name: &str| {
        element
            .attr_local(name)
            .and_then(|text| Length::parse(text, 96.0))
            .and_then(|length| match length {
                Length::Inches(inches) => Some(inches),
                Length::Percent(_) => None,
            })
    };
    let Some(doc) = std::str::from_utf8(styles).ok().and_then(|text| {
        xml::parse(
            text,
            &XmlLimits::from_conversion_limits(&context.conversion_limits()),
            XmlOptions::default(),
        )
        .ok()
    }) else {
        return FALLBACK_TEXT_WIDTH;
    };
    let mut pending = vec![&doc.root];
    while let Some(element) = pending.pop() {
        if element.name.local.as_str() == "page-layout-properties" {
            let Some(page) = inches(element, "page-width") else {
                return FALLBACK_TEXT_WIDTH;
            };
            let margins = inches(element, "margin-left").unwrap_or(0.0)
                + inches(element, "margin-right").unwrap_or(0.0);
            let width = page - margins;
            return if width.is_finite() {
                width
            } else {
                FALLBACK_TEXT_WIDTH
            };
        }
        let start = pending.len();
        pending.extend(element.elements());
        pending.get_mut(start..).unwrap_or_default().reverse();
    }
    FALLBACK_TEXT_WIDTH
}

/// Computes the `svg:width`, `svg:height` and the optional `style:rel-width`
/// and `style:rel-height` of an image frame from the `width` and `height`
/// attributes and the natural size of the image in points, as <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> does.
/// A given length shows at most 5 decimals; a length that the other dimension
/// and the aspect ratio give shows in full precision.
fn frame_size(
    width: Option<&str>,
    height: Option<&str>,
    natural: (f64, f64),
    dpi: f64,
    text_width: f64,
) -> (Option<String>, Option<String>, Option<(String, String)>) {
    let width = width.and_then(|text| Length::parse(text, dpi));
    let height = height.and_then(|text| Length::parse(text, dpi));
    let ratio = natural.0 / natural.1;
    let points = |value: f64| Some(weavon_data::concat2(&(show_double(value)), "pt"));
    let given = |inches: f64| Some(weavon_data::concat2(&(show_fixed(inches)), "in"));
    let derived = |inches: f64| Some(weavon_data::concat2(&(show_double(inches)), "in"));
    // A length that the aspect ratio gives must stay a finite number:
    // Pandoc writes `Infinity` for an overflow, which is not a valid
    // length. Such an image keeps its natural size.
    let scaled = |given_inches: f64, derived_inches: f64| {
        derived_inches
            .is_finite()
            .then_some((given_inches, derived_inches))
    };
    match (width, height) {
        (None, None) => (points(natural.0), points(natural.1), None),
        (Some(Length::Percent(percent)), None) => (
            points(natural.0),
            points(natural.1),
            Some((
                weavon_data::concat2(&(show_double(percent)), "%"),
                "scale".into(),
            )),
        ),
        (None, Some(Length::Percent(percent))) => (
            points(natural.0),
            points(natural.1),
            Some((
                "scale".into(),
                weavon_data::concat2(&(show_double(percent)), "%"),
            )),
        ),
        (Some(Length::Inches(w)), Some(Length::Inches(h))) => (given(w), given(h), None),
        (Some(w), _) => {
            // <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> writes the height for a percentage width with at
            // most 5 decimals too.
            let percent = matches!(w, Length::Percent(_));
            let w = w.inches(text_width);
            match scaled(w, w / ratio) {
                Some((w, h)) if percent => (given(w), given(h), None),
                Some((w, h)) => (given(w), derived(h), None),
                None => (points(natural.0), points(natural.1), None),
            }
        }
        (None, Some(h)) => {
            let h = h.inches(text_width);
            match scaled(h, h * ratio) {
                Some((h, w)) => (derived(w), given(h), None),
                None => (points(natural.0), points(natural.1), None),
            }
        }
    }
}

fn odt_svg_size(bytes: &[u8], limits: &XmlLimits, dpi: u32) -> Option<(u32, u32)> {
    let xml = xml::parse(
        std::str::from_utf8(bytes).ok()?,
        limits,
        XmlOptions::default(),
    )
    .ok()?;
    let root = xml.root;
    let has_size = ["width", "height"]
        .iter()
        .all(|name| root.attr_local(name).is_some_and(valid_svg_number));
    if !has_size {
        let view_box = root.attr_local("viewBox")?;
        if !view_box
            .split(|c: char| c.is_ascii_whitespace() || c == ',')
            .filter(|part| !part.is_empty())
            .all(valid_svg_number)
        {
            return None;
        }
    }
    let size = image_size(bytes, dpi).ok()?;
    Some((size.width, size.height))
}

fn valid_svg_number(value: &str) -> bool {
    let text = value.trim_start();
    text.strip_prefix('-')
        .unwrap_or(text)
        .starts_with(|c: char| c.is_ascii_digit())
}

fn valid_uri_reference(url: &str) -> bool {
    let (url, fragment) = url.split_once('#').unwrap_or((url, ""));
    let (path, query) = url.split_once('?').unwrap_or((url, ""));
    let path = if let Some(rest) = path.strip_prefix("//") {
        let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
        if !valid_uri_authority(authority) {
            return false;
        }
        path
    } else {
        path
    };
    valid_uri_component(path, b":@/")
        && valid_uri_component(query, b":@/?")
        && valid_uri_component(fragment, b":@/?")
}

fn valid_uri_authority(authority: &str) -> bool {
    let (user, host) = authority.split_once('@').unwrap_or(("", authority));
    if !valid_uri_component(user, b":") {
        return false;
    }
    if let Some(literal) = host.strip_prefix('[') {
        let Some((ip, port)) = literal.split_once(']') else {
            return false;
        };
        let future = ip
            .strip_prefix(['v', 'V'])
            .and_then(|rest| rest.split_once('.'));
        let valid_ip = ip.parse::<std::net::Ipv6Addr>().is_ok()
            || future.is_some_and(|(version, address)| {
                !version.is_empty()
                    && version.bytes().all(|b| b.is_ascii_hexdigit())
                    && !address.is_empty()
                    && !address.contains('%')
                    && valid_uri_component(address, b":")
            });
        return valid_ip && (port.is_empty() || port.strip_prefix(':').is_some_and(ascii_digits));
    }
    let (host, port) = host.split_once(':').unwrap_or((host, ""));
    valid_uri_component(host, b"") && ascii_digits(port)
}

fn ascii_digits(text: &str) -> bool {
    text.bytes().all(|b| b.is_ascii_digit())
}

pub(super) fn valid_uri_component(value: &str, extra: &[u8]) -> bool {
    let mut bytes = value.bytes();
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            if !bytes.next().is_some_and(|b| b.is_ascii_hexdigit())
                || !bytes.next().is_some_and(|b| b.is_ascii_hexdigit())
            {
                return false;
            }
        } else if !byte.is_ascii_alphanumeric()
            && !b"-._~!$&'()*+,;=".contains(&byte)
            && !extra.contains(&byte)
        {
            return false;
        }
    }
    true
}

fn image_density(bytes: &[u8]) -> Option<(f64, f64)> {
    let (x, y, scale) = match bytes {
        [
            0xff,
            0xd8,
            0xff,
            0xe0,
            _,
            _,
            b'J',
            b'F',
            b'I',
            b'F',
            0,
            _,
            _,
            unit,
            x1,
            x2,
            y1,
            y2,
            ..,
        ] => {
            let scale = match unit {
                1 => (1, 1),
                2 => (254, 100),
                _ => return None,
            };
            (
                u32::from(u16::from_be_bytes([*x1, *x2])),
                u32::from(u16::from_be_bytes([*y1, *y2])),
                scale,
            )
        }
        [137, b'P', b'N', b'G', 13, 10, 26, 10, chunks @ ..] => {
            let mut chunks = chunks;
            loop {
                let [l1, l2, l3, l4, kind @ ..] = chunks else {
                    return None;
                };
                let length = u32::from_be_bytes([*l1, *l2, *l3, *l4]) as usize;
                if let [
                    b'p',
                    b'H',
                    b'Y',
                    b's',
                    x1,
                    x2,
                    x3,
                    x4,
                    y1,
                    y2,
                    y3,
                    y4,
                    1,
                    ..,
                ] = kind
                    && length == 9
                {
                    break (
                        u32::from_be_bytes([*x1, *x2, *x3, *x4]),
                        u32::from_be_bytes([*y1, *y2, *y3, *y4]),
                        (254, 10_000),
                    );
                }
                if kind.starts_with(b"IDAT") {
                    return None;
                }
                chunks = chunks.get(length.checked_add(12)?..)?;
            }
        }
        _ => return None,
    };
    // <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> drops the fraction of the dots per inch: 3780 dots per metre give 96, not 96.012.
    let (numerator, denominator) = scale;
    let dpi = |dots: u32| u64::from(dots) * numerator / denominator;
    let (x, y) = (dpi(x), dpi(y));
    (x > 0 && y > 0).then_some((x as f64, y as f64))
}

enum FetchOutcome {
    Found(Vec<u8>, Option<weavon_ast::Text>, String),
    NotFound(String),
    InvalidScheme,
}

fn fetch(context: &mut Context, url: &str) -> FetchOutcome {
    let max = context.limits.max_resource_size;
    if let Some(item) = context.media.get(url) {
        return if item.contents.len() as u64 <= max {
            FetchOutcome::Found(
                item.contents.clone(),
                Some(item.mime_type.clone()),
                url.to_owned(),
            )
        } else {
            FetchOutcome::NotFound(url.to_owned())
        };
    }
    if url.starts_with("data:") {
        return match decode_data_uri(url, max) {
            Some((mime, bytes)) => FetchOutcome::Found(
                bytes,
                Some(weavon_core::shared::text_from(&mime)),
                url.to_owned(),
            ),
            None => FetchOutcome::NotFound(url.to_owned()),
        };
    }
    if url.starts_with("https://") || url.starts_with("http://") {
        let headers = context.state.request_headers.clone();
        return match context.host().fetch_url(url, &headers) {
            Ok((body, mime)) if body.len() as u64 <= max => {
                FetchOutcome::Found(body, mime, url.to_owned())
            }
            _ => FetchOutcome::NotFound(url.to_owned()),
        };
    }
    if let Some(resolved) =
        weavon_core::resolve_resource_url(context.state.source_url.as_deref(), url)
    {
        let headers = context.state.request_headers.clone();
        return match context.host().fetch_url(&resolved, &headers) {
            Ok((body, mime)) if body.len() as u64 <= max => {
                FetchOutcome::Found(body, mime, resolved)
            }
            _ => FetchOutcome::NotFound(url.to_owned()),
        };
    }
    let limit = usize::try_from(max).unwrap_or(usize::MAX);
    let mode = context.compat_mode();
    let resource = weavon_core::local_resource(url, mode);
    let name = match &resource {
        weavon_core::LocalResource::Path(name)
        | weavon_core::LocalResource::FileUri { path: name, .. } => name.as_str(),
        weavon_core::LocalResource::InvalidFileUri => {
            return FetchOutcome::NotFound(url.to_owned());
        }
        weavon_core::LocalResource::InvalidScheme => return FetchOutcome::InvalidScheme,
    };
    let mime_src = resource.mime_source(url, mode).to_owned();
    let path = Path::new(name);
    if name.starts_with('/') || path.is_absolute() || context.state.resource_path.is_empty() {
        if let Ok(bytes) = context.read_file_limited(name, limit) {
            return FetchOutcome::Found(bytes, None, mime_src);
        }
        return FetchOutcome::NotFound(name.to_owned());
    }
    for dir in context.state.resource_path.clone() {
        let candidate = if dir == "." || dir.is_empty() {
            name.to_owned()
        } else {
            let Some(joined) = Path::new(&dir).join(path).to_str().map(str::to_owned) else {
                continue;
            };
            joined
        };
        if let Ok(bytes) = context.read_file_limited(&candidate, limit) {
            return FetchOutcome::Found(bytes, None, mime_src);
        }
    }
    FetchOutcome::NotFound(name.to_owned())
}
