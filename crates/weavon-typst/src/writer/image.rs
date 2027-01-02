use weavon_ast::{Attr, Inline, Target};
use weavon_core::shared::{has_valid_escapes, percent_bytes, stringify};

use super::{Renderer, quoted};

impl Renderer<'_> {
    pub(super) fn image(&self, attr: &Attr, alt: &[Inline], target: &Target) -> String {
        let mut args = vec![image_source(&target.url)];
        for name in ["height", "width"] {
            if let Some(value) = attr.get(name).and_then(|s| dimension(s, self.options.dpi)) {
                args.push(weavon_data::concat3(name, ": ", &value));
            }
        }
        let alt = attr
            .get("alt")
            .map(str::to_owned)
            .unwrap_or_else(|| (stringify(alt)).into_string());
        if !alt.is_empty() {
            args.push(weavon_data::concat2("alt: ", &(quoted(&alt))));
        }
        weavon_data::concat3("image(", &(args.join(", ")), ")")
    }
}

fn dimension(text: &str, dpi: i64) -> Option<String> {
    let text = text.trim();
    let end = text
        .find(|c: char| c.is_ascii_alphabetic() || c == '%')
        .unwrap_or(text.len());
    let value: f64 = weavon_core::shared::str_to(text, end).trim().parse().ok()?;
    if !value.is_finite() {
        return None;
    }
    Some(match weavon_core::shared::str_from(text, end) {
        "pt" | "mm" | "cm" | "in" | "em" => {
            format!("{value}{}", weavon_core::shared::str_from(text, end))
        }
        "%" => format!("{value:?}%"),
        "px" | "" if dpi > 0 => weavon_data::concat2(
            format!("{:.5}", value / dpi as f64)
                .trim_end_matches('0')
                .trim_end_matches('.'),
            "in",
        ),
        _ => return None,
    })
}

fn image_source(url: &str) -> String {
    let Some((header, data)) = url.strip_prefix("data:").and_then(|s| s.split_once(',')) else {
        return quoted(&weavon_core::shared::percent_decode(url));
    };
    if !has_valid_escapes(data) {
        return quoted(url);
    }
    let mut bytes = percent_bytes(data);
    if header.ends_with(";base64") {
        let mut decoded = Vec::new();
        let mut bits = 0u32;
        let mut count = 0;
        for byte in bytes {
            let value = match byte {
                b'A'..=b'Z' => byte - b'A',
                b'a'..=b'z' => byte - b'a' + 26,
                b'0'..=b'9' => byte - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                b'=' => break,
                b if b.is_ascii_whitespace() => continue,
                _ => return quoted(url),
            };
            bits = (bits << 6) | u32::from(value);
            count += 6;
            if count >= 8 {
                count -= 8;
                decoded.push((bits >> count) as u8);
            }
        }
        bytes = decoded;
    }
    if header.starts_with("image/svg+xml")
        && let Ok(svg) = std::str::from_utf8(&bytes)
    {
        return weavon_data::concat3("bytes(", &(quoted(svg)), ")");
    }
    let numbers = bytes
        .iter()
        .map(u8::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let comma = if bytes.len() == 1 { "," } else { "" };
    weavon_data::concat4("bytes((", &numbers, comma, "))")
}
