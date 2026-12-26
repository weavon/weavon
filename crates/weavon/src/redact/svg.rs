//! Redacts the text of an SVG image.

use weavon_core::shared::IntoText;

use crate::shared::{Quotes, escape_html_into, named_entity, numeric_entity};

use super::{Category, Scrubber};

impl Scrubber<'_> {
    /// Returns the SVG image with its sensitive text replaced. Element names,
    /// attribute names, drawing data and base64 data do not change. Returns
    /// `None` for an image that is not well formed, and for an image with
    /// sensitive text that this function cannot replace.
    pub(super) fn svg(&mut self, contents: &[u8]) -> Option<Vec<u8>> {
        let mut rest = std::str::from_utf8(contents).ok()?;
        let mut out = String::with_capacity(rest.len());
        // The redacted text of the image. A NUL shows a tag inside a line.
        let mut lines = String::new();
        loop {
            let (text, markup) = rest.split_at(rest.find('<').unwrap_or(rest.len()));
            lines.push_str(&self.svg_value(text, true, &mut out)?);
            if markup.is_empty() {
                break;
            }
            if let Some(comment) = markup.strip_prefix("<!--") {
                let (comment, after) = comment.split_once("-->")?;
                let mut clean = String::new();
                self.svg_value(comment, true, &mut clean)?;
                if clean == comment {
                    out.push_str(&weavon_ast::join_text!("<!--", comment, "-->"));
                } else {
                    self.report.comments += 1;
                }
                rest = after;
            } else if let Some(data) = markup.strip_prefix("<![CDATA[") {
                let (data, after) = data.split_once("]]>")?;
                let mut escaped = String::new();
                escape_html_into(data, Quotes::None, &mut escaped);
                lines.push_str(&self.svg_value(&escaped, true, &mut out)?);
                rest = after;
            } else if markup.starts_with("<!") || markup.starts_with("<?") {
                let mut end = markup.find('>')?;
                if markup.get(..end)?.contains('[') {
                    end = markup.find(']')?;
                    end += markup.get(end..)?.find('>')?;
                }
                let (declaration, after) = markup.split_at_checked(end + 1)?;
                if !self.hits(declaration).is_empty() {
                    return None;
                }
                out.push_str(declaration);
                rest = after;
            } else {
                let start = out.len();
                rest = self.svg_tag(markup, &mut out)?;
                let tag = out.get(start + 1..)?;
                let closes = tag.ends_with("/>");
                let tag = tag.split([' ', '\t', '\r', '\n', '/', '>']).next()?;
                let local = tag.rsplit(':').next()?;
                let inline = weavon_ast::is_name!(local, "tspan" | "textPath" | "a" | "");
                lines.push(if inline { '\0' } else { '\n' });
                if local == "metadata" && !closes && self.scrubs_metadata() {
                    let (_, after) = rest.split_once(&*weavon_ast::join_text!("</", tag))?;
                    rest = after.split_once('>')?.1;
                    out.truncate(start);
                    self.report.metadata_keys.push("[custom]");
                }
            }
        }
        let joined = lines.replace('\0', "");
        let words: Vec<_> = lines
            .split(|c: char| c == '\0' || c.is_whitespace())
            .filter(|word| !word.is_empty())
            .collect();
        let divided = !self.hits(&joined).is_empty()
            || self
                .hits(&words.join(" "))
                .iter()
                .any(|hit| matches!(hit.2, Category::Term | Category::Pattern));
        (!divided).then(|| out.into_bytes())
    }

    /// Writes the first tag of `markup` and returns the markup after it.
    fn svg_tag<'a>(&mut self, mut markup: &'a str, out: &mut String) -> Option<&'a str> {
        loop {
            let (before, after) = markup.split_at_checked(markup.find(['"', '\'', '>'])? + 1)?;
            out.push_str(before);
            let quote = before.chars().next_back()?;
            if quote == '>' {
                return (!before.contains('=')).then_some(after);
            }
            let (value, after) = after.split_once(quote)?;
            let name = before
                .trim_end_matches(quote)
                .trim_end()
                .strip_suffix('=')?;
            let name = name.trim_end().rsplit(char::is_whitespace).next()?;
            if weavon_ast::is_name!(
                name,
                "d" | "points" | "viewBox" | "transform" | "gradientTransform" | "patternTransform"
            ) {
                out.push_str(value);
            } else if name.starts_with("xmlns") {
                if !value.contains("w3.org") && !self.hits(value).is_empty() {
                    return None;
                }
                out.push_str(value);
            } else {
                let has_words = (value.as_bytes().windows(2))
                    .any(|pair| pair.iter().all(u8::is_ascii_alphabetic));
                let numbers = has_words
                    || name.contains(':')
                    || name.starts_with("aria-")
                    || name.starts_with("data-")
                    || weavon_ast::is_name!(
                        name,
                        "id" | "class" | "href" | "title" | "name" | "alt" | "content" | "label"
                    );
                self.svg_value(value, numbers, out)?;
            }
            out.push(quote);
            markup = after;
        }
    }

    /// Writes `source` with its sensitive spans replaced and returns the
    /// decoded text without base64 data. `numbers` is `false` for a value
    /// such as a size, in which a number is not an address or a telephone
    /// number. Returns `None` for base64 data that can hold text.
    fn svg_value(&mut self, source: &str, numbers: bool, out: &mut String) -> Option<String> {
        let mut words = String::new();
        let mut rest = source;
        while let Some(at) = rest.find(";base64,") {
            let (head, after) = rest.split_at_checked(at + ";base64,".len())?;
            // A line break in the data can be a character reference.
            let is_data = |c: char| c.is_ascii_alphanumeric() || "+/=&#; \t\r\n".contains(c);
            let end = after.find(|c| !is_data(c)).unwrap_or(after.len());
            let (data, after) = after.split_at_checked(end)?;
            let (_, kind) = head.rsplit_once("data:")?;
            if kind.starts_with("image/svg")
                || !(kind.starts_with("image/") || kind.contains("font"))
            {
                return None;
            }
            words.push_str(&self.svg_text(head, numbers, out)?);
            out.push_str(data);
            rest = after;
        }
        words.push_str(&self.svg_text(rest, numbers, out)?);
        Some(words)
    }

    /// Does the work of [`Self::svg_value`] for text with no base64 data.
    /// Returns `None` for sensitive text beside an entity of the document.
    fn svg_text(&mut self, source: &str, numbers: bool, out: &mut String) -> Option<String> {
        let (text, has_entity) = decoded(source);
        let mut hits = self.hits(&text);
        if !numbers {
            hits.retain(|hit| {
                matches!(
                    hit.2,
                    Category::Email | Category::Secret | Category::Term | Category::Pattern
                )
            });
        }
        if hits.is_empty() {
            out.push_str(source);
            return Some(text);
        }
        if has_entity {
            return None;
        }
        let mut clean = text.into_text();
        self.replace_hits(&mut clean, hits);
        escape_html_into(&clean, Quotes::Both, out);
        Some(clean.into())
    }
}

/// Returns `source` with each character reference decoded, and `true` when it
/// also has a reference to an entity that is not a standard one.
fn decoded(source: &str) -> (String, bool) {
    let mut parts = source.split('&');
    let mut out = parts.next().unwrap_or_default().to_owned();
    let mut has_entity = false;
    for part in parts {
        let (name, after) = part.split_once(';').unwrap_or((part, ""));
        let number = name.strip_prefix('#').and_then(|digits| {
            let hex = digits.strip_prefix(['x', 'X']);
            numeric_entity(hex.unwrap_or(digits), hex.is_some())
        });
        if let Some(character) = number {
            out.push(character);
            out.push_str(after);
        } else if let Some(characters) = named_entity(name) {
            out.push_str(characters);
            out.push_str(after);
        } else {
            has_entity = true;
            out.push('&');
            out.push_str(part);
        }
    }
    (out, has_entity)
}

#[cfg(test)]
mod tests {
    use super::super::{RedactOptions, RedactProfile, redact_document};
    use crate::{MediaBag, MediaItem, Result};
    use weavon_ast::Pandoc;

    /// Returns the image after the redaction of `terms`.
    fn redacted(
        svg: &str,
        terms: &[&str],
        change: fn(&mut RedactOptions),
    ) -> Result<Option<String>> {
        let mut media = MediaBag::default();
        media.insert(
            "a.svg",
            MediaItem {
                mime_type: "image/svg+xml".into(),
                contents: svg.as_bytes().to_vec(),
            },
        );
        let mut options = RedactOptions {
            terms: terms.iter().map(|&term| term.into()).collect(),
            case_insensitive: true,
            ..RedactOptions::default()
        };
        change(&mut options);
        let report = redact_document(&mut Pandoc::default(), &mut media, &options)?;
        let image = media
            .get("a.svg")
            .map(|image| String::from_utf8_lossy(&image.contents).into_owned());
        assert_eq!(report.skipped_images, usize::from(image.is_none()), "{svg}");
        Ok(image)
    }

    #[test]
    fn text_and_text_attributes_are_redacted() -> Result<()> {
        for (svg, expected) in [
            (
                r##"<svg><path id="Falcon"/><use href="#Falcon"/><text x="1">10.1.2.3 Falcon</text></svg>"##,
                r##"<svg><path id="[REDACTED]"/><use href="#[REDACTED]"/><text x="1">[REDACTED] [REDACTED]</text></svg>"##,
            ),
            (
                "<svg><!-- a --><!-- Falcon --></svg>",
                "<svg><!-- a --></svg>",
            ),
            (
                r##"<svg><g alt="Call 212-555-1234"/><g id="h-10.1.2.3" fill="url(#h-10.1.2.3)"/></svg>"##,
                r##"<svg><g alt="Call [REDACTED]"/><g id="h-[REDACTED]" fill="url(#h-[REDACTED])"/></svg>"##,
            ),
            (
                r#"<svg><image href="data:image/png;name=Falcon;base64,AAAA"/><animate values="Falcon;b"/></svg>"#,
                r#"<svg><image href="data:image/png;name=[REDACTED];base64,AAAA"/><animate values="[REDACTED];b"/></svg>"#,
            ),
            (
                "<svg><text>A &amp; Fal&#99;on</text></svg>",
                "<svg><text>A &amp; [REDACTED]</text></svg>",
            ),
            (
                "<svg><text>A Fal&#173;con</text></svg>",
                "<svg><text>A [REDACTED]</text></svg>",
            ),
            (
                "<svg><style><![CDATA[p > .falcon {}]]></style></svg>",
                "<svg><style>p &gt; .[REDACTED] {}</style></svg>",
            ),
        ] {
            assert_eq!(
                redacted(svg, &["Falcon"], |_| ())?.as_deref(),
                Some(expected)
            );
        }
        let quoted = redacted("<svg><text>Falcon</text></svg>", &["Falcon"], |options| {
            options.replacement = Some("<R&D>".into());
        })?;
        assert_eq!(
            quoted.as_deref(),
            Some("<svg><text>&lt;R&amp;D&gt;</text></svg>")
        );
        Ok(())
    }

    #[test]
    fn markup_and_drawing_data_stay() -> Result<()> {
        let svg = r##"<?xml version="1.0"?><!DOCTYPE svg [<!ENTITY ns "x">]><svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><linearGradient gradientTransform="translate(1.2.3.4)"/><path d="M 1.5.3.2" stroke-dasharray="555 123 4567"/><image href="data:image/png;base64,LinTran&#10;Lin"/><path style="&st0;"/><line x1="192.168.1.10"/><style>@font-face{src:url(data:font/woff;base64,LinTran)}</style><text>555</text><text>123</text><text>4567</text></svg>"##;
        assert_eq!(
            redacted(svg, &["Lin", "Tran"], |_| ())?.as_deref(),
            Some(svg)
        );
        Ok(())
    }

    #[test]
    fn an_image_that_cannot_be_cleaned_is_omitted() -> Result<()> {
        for svg in [
            "<svg><text><tspan>Project Fal</tspan><tspan>con</tspan></text></svg>",
            "<svg><text>Project\n  Falcon</text></svg>",
            "<svg><text>Project</text><text>Falcon</text></svg>",
            r#"<svg><image href=" data:image/svg+xml;base64,PHN2Zy8+"/></svg>"#,
            "<svg><style>a{b:url(data:image/svg+xml;base64,PHN2Zy8+)}</style></svg>",
            r#"<svg><a href="data:text/plain;base64,RmFsY29u"/></svg>"#,
            "<svg><text>A ;base64, Project Falcon</text></svg>",
            r#"<svg xmlns:a="https://a.example/Project Falcon"/>"#,
            r#"<svg><g style="&st0;Project Falcon"/></svg>"#,
            r#"<!DOCTYPE svg [<!ENTITY x "Project Falcon">]><svg>&x;</svg>"#,
            "<svg><text x=1>a</text></svg>",
            "<svg",
        ] {
            assert_eq!(redacted(svg, &["Project Falcon"], |_| ())?, None, "{svg}");
        }
        Ok(())
    }

    #[test]
    fn a_metadata_scrub_removes_the_metadata_element() -> Result<()> {
        let svg = "<svg><metadata id='m'><dc:creator>Jane Doe</dc:creator></metadata><metadata/><g/></svg>";
        let kept = redacted(svg, &[], |options| options.profile = RedactProfile::Pii)?;
        assert_eq!(kept.as_deref(), Some(svg));
        let clean = redacted(svg, &[], |options| {
            options.profile = RedactProfile::Metadata
        })?;
        assert_eq!(clean.as_deref(), Some("<svg><metadata/><g/></svg>"));
        Ok(())
    }
}
