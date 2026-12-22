//! Citation Style Language (CSL) data that Weavon embeds.

use std::sync::OnceLock;

/// Returns the Weavon Author–Date style in CSL XML.
///
/// The style is compressed in the program and decompressed at the first call.
pub fn default_style() -> &'static str {
    crate::blob::text(crate::blob::CSL_STYLE)
}

static CSL_TERMS_BLOB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/csl-terms.zlib"));

struct TermRow {
    name: u8,
    fm: u8,
    gm: u8,
    single: String,
    multiple: String,
}

struct CslTerms {
    raw: String,
    tag_spans: Vec<(usize, usize)>,
    name_spans: Vec<(usize, usize)>,
    offsets: Vec<usize>,
    rows: Vec<TermRow>,
}

fn csl_terms() -> &'static CslTerms {
    static DATA: OnceLock<CslTerms> = OnceLock::new();
    DATA.get_or_init(|| {
        let bytes = crate::inflate_zlib(CSL_TERMS_BLOB).unwrap_or_default();
        let mut pos = 0usize;
        let next_nul = |b: &[u8], pos: &mut usize| -> (usize, usize) {
            let start = *pos;
            let mut end = start;
            while end < b.len() && b[end] != 0 {
                end += 1;
            }
            *pos = (end + 1).min(b.len());
            (start, end)
        };
        let (ts, te) = next_nul(&bytes, &mut pos);
        let (ns, ne) = next_nul(&bytes, &mut pos);
        let mut raw = String::new();
        let mut push_list = |slice: &[u8]| -> Vec<(usize, usize)> {
            let s = std::str::from_utf8(slice).unwrap_or_default();
            let base = raw.len();
            raw.push_str(s);
            let mut spans = Vec::new();
            let mut off = 0usize;
            for part in s.split('\n') {
                spans.push((base + off, base + off + part.len()));
                off += part.len() + 1;
            }
            spans
        };
        let tag_spans = push_list(bytes.get(ts..te).unwrap_or_default());
        let name_spans = push_list(bytes.get(ns..ne).unwrap_or_default());
        let mut offsets = Vec::with_capacity(tag_spans.len() + 1);
        offsets.push(0);
        let mut total = 0usize;
        for _ in 0..tag_spans.len() {
            let lo = bytes.get(pos).copied().unwrap_or(0);
            let hi = bytes.get(pos + 1).copied().unwrap_or(0);
            pos += 2;
            total += usize::from(u16::from_le_bytes([lo, hi]));
            offsets.push(total);
        }
        let name_start = pos;
        let fm_start = name_start + total;
        let gm_start = fm_start + total;
        let mut s_pos = gm_start + total;
        let mut s_ranges = Vec::with_capacity(total);
        for _ in 0..total {
            s_ranges.push(next_nul(&bytes, &mut s_pos));
        }
        let mut m_pos = s_pos;
        let mut rows = Vec::with_capacity(total);
        for (i, (ss, se)) in s_ranges.into_iter().enumerate() {
            let name = bytes.get(name_start + i).copied().unwrap_or(0);
            let fm = bytes.get(fm_start + i).copied().unwrap_or(0);
            let gm = bytes.get(gm_start + i).copied().unwrap_or(0);
            let single = std::str::from_utf8(bytes.get(ss..se).unwrap_or_default())
                .unwrap_or_default()
                .to_owned();
            let multiple = match fm >> 3 {
                0 => String::new(),
                1 => single.clone(),
                _ => {
                    let lcp = usize::from(bytes.get(m_pos).copied().unwrap_or(0));
                    m_pos += 1;
                    let (ms, me) = next_nul(&bytes, &mut m_pos);
                    let suffix = std::str::from_utf8(bytes.get(ms..me).unwrap_or_default())
                        .unwrap_or_default();
                    let prefix = single.get(..lcp).unwrap_or_default();
                    crate::concat2(prefix, suffix)
                }
            };
            rows.push(TermRow {
                name,
                fm,
                gm,
                single,
                multiple,
            });
        }
        CslTerms {
            raw,
            tag_spans,
            name_spans,
            offsets,
            rows,
        }
    })
}

fn csl_span<'a>(raw: &'a str, spans: &[(usize, usize)], idx: usize) -> &'a str {
    let Some(&(s, e)) = spans.get(idx) else {
        return "";
    };
    raw.get(s..e).unwrap_or_default()
}

fn tag_rows(tag: &str) -> &'static [TermRow] {
    let data = csl_terms();
    let Ok(idx) = data
        .tag_spans
        .binary_search_by(|&(s, e)| data.raw.get(s..e).unwrap_or_default().cmp(tag))
    else {
        return &[];
    };
    let start = data.offsets.get(idx).copied().unwrap_or(0);
    let end = data.offsets.get(idx + 1).copied().unwrap_or(start);
    data.rows.get(start..end).unwrap_or_default()
}

/// The CSL locales: a header row, then one locale per row.
fn locales() -> &'static str {
    crate::blob::text(crate::blob::CSL_LOCALES)
}

fn rows<const N: usize>(table: &'static str) -> impl Iterator<Item = [&'static str; N]> {
    table.lines().skip(1).filter_map(|line| {
        let mut cells = line.split('\t');
        let mut row = [""; N];
        for cell in &mut row {
            *cell = cells.next()?;
        }
        cells.next().is_none().then_some(row)
    })
}

/// Returns the tags of all embedded CSL locales, in sorted order.
pub fn locale_tags() -> &'static [&'static str] {
    static TAGS: OnceLock<Vec<&'static str>> = OnceLock::new();
    TAGS.get_or_init(|| rows::<6>(locales()).map(|[tag, ..]| tag).collect())
}

/// Returns the singular and plural page labels, in long then short form.
///
/// Identical labels can occur more than once. Returns `None` if the exact tag
/// has no page terms.
pub fn page_labels(tag: &str) -> Option<Vec<&'static str>> {
    let data = csl_terms();
    let mut labels = Vec::new();
    for row in tag_rows(tag) {
        if csl_span(&data.raw, &data.name_spans, usize::from(row.name)) == "page" {
            let single = row.single.as_str();
            labels.push(single);
            labels.push(if row.multiple.is_empty() {
                single
            } else {
                row.multiple.as_str()
            });
        }
    }
    (!labels.is_empty()).then_some(labels)
}

/// Builds CSL locale XML for the exact tag. Returns `None` for an unknown tag.
pub fn locale_xml(tag: &str) -> Option<String> {
    let [tag, quote, ordinal, text, numeric, _] =
        rows::<6>(locales()).find(|[row_tag, ..]| *row_tag == tag)?;
    let mut xml = String::from("<locale xmlns=\"http://purl.org/net/xbiblio/csl\" version=\"1.0\"");
    attribute(&mut xml, "xml:lang", tag);
    xml.push_str("><style-options");
    optional_attribute(&mut xml, "punctuation-in-quote", quote);
    optional_attribute(&mut xml, "limit-day-ordinals-to-day-1", ordinal);
    xml.push_str("/>");
    date(&mut xml, "text", text)?;
    // CSL locale files require a date format. Page-only locales use the
    // numeric format of the fallback locale.
    let numeric = if numeric.is_empty() {
        rows::<6>(locales()).find(|[tag, ..]| *tag == "en-US")?[4]
    } else {
        numeric
    };
    date(&mut xml, "numeric", numeric)?;
    xml.push_str("<terms>");
    const FORMS: [&str; 5] = ["long", "short", "verb", "verb-short", "symbol"];
    const GENDERS: [&str; 3] = ["", "masculine", "feminine"];
    const MATCHES: [&str; 4] = ["", "last-digit", "last-two-digits", "whole-number"];
    let data = csl_terms();
    for row in tag_rows(tag) {
        let name = csl_span(&data.raw, &data.name_spans, usize::from(row.name));
        let form = FORMS.get(usize::from(row.fm & 7)).copied().unwrap_or("");
        let gender = GENDERS.get(usize::from(row.gm & 3)).copied().unwrap_or("");
        let gender_form = GENDERS
            .get(usize::from((row.gm >> 2) & 3))
            .copied()
            .unwrap_or("");
        let matching = MATCHES
            .get(usize::from((row.gm >> 4) & 3))
            .copied()
            .unwrap_or("");
        xml.push_str("<term");
        attribute(&mut xml, "name", name);
        attribute(&mut xml, "form", form);
        optional_attribute(&mut xml, "gender", gender);
        optional_attribute(&mut xml, "gender-form", gender_form);
        optional_attribute(&mut xml, "match", matching);
        xml.push('>');
        if row.multiple.is_empty() {
            escape(&mut xml, &row.single);
        } else {
            xml.push_str("<single>");
            escape(&mut xml, &row.single);
            xml.push_str("</single><multiple>");
            escape(&mut xml, &row.multiple);
            xml.push_str("</multiple>");
        }
        xml.push_str("</term>");
    }
    xml.push_str("</terms></locale>");
    Some(xml)
}

fn date(xml: &mut String, form: &str, pattern: &str) -> Option<()> {
    if pattern.is_empty() {
        return Some(());
    }
    let (prefix, parts) = pattern.split_once('{')?;
    xml.push_str("<date");
    attribute(xml, "form", form);
    xml.push('>');
    for (index, part) in parts.split('{').enumerate() {
        let (definition, suffix) = part.split_once('}')?;
        let (name, part_form) = definition.split_once(':').unwrap_or((definition, ""));
        xml.push_str("<date-part");
        attribute(xml, "name", name);
        optional_attribute(xml, "form", part_form);
        if index == 0 {
            optional_attribute(xml, "prefix", prefix);
        }
        optional_attribute(xml, "suffix", suffix);
        xml.push_str("/>");
    }
    xml.push_str("</date>");
    Some(())
}

fn optional_attribute(xml: &mut String, name: &str, value: &str) {
    if !value.is_empty() {
        attribute(xml, name, value);
    }
}

fn attribute(xml: &mut String, name: &str, value: &str) {
    xml.push(' ');
    xml.push_str(name);
    xml.push_str("=\"");
    escape(xml, value);
    xml.push('"');
}

fn escape(xml: &mut String, text: &str) {
    for ch in text.chars() {
        match ch {
            '&' => xml.push_str("&amp;"),
            '<' => xml.push_str("&lt;"),
            '>' => xml.push_str("&gt;"),
            '"' => xml.push_str("&quot;"),
            '\'' => xml.push_str("&apos;"),
            _ => xml.push(ch),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    const CORE: [&str; 7] = [
        "de-DE", "en-GB", "en-US", "es-ES", "fr-FR", "it-IT", "zh-CN",
    ];
    /// Locales with month names, marks and page terms only.
    const PARTIAL: [&str; 2] = ["bal-PK", "brh-PK"];
    const EXTENDED: bool = cfg!(feature = "full-csl-locales");

    fn has_dates(tag: &str) -> bool {
        EXTENDED || CORE.contains(&tag)
    }

    fn table(name: &str) -> &'static str {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data/csl");
        Box::leak(
            std::fs::read_to_string(path.join(name))
                .unwrap_or_default()
                .into_boxed_str(),
        )
    }

    fn term_names(tag: &str) -> BTreeSet<&'static str> {
        let data = csl_terms();
        tag_rows(tag)
            .iter()
            .map(|row| csl_span(&data.raw, &data.name_spans, usize::from(row.name)))
            .collect()
    }

    #[test]
    fn full_locales_have_every_term() {
        // English and French give single ordinal numbers their own suffixes.
        let mut inventory = term_names("en-US");
        inventory.retain(|name| !name.starts_with("ordinal-"));
        let mut full = 0;
        for &tag in locale_tags() {
            let missing: Vec<_> = inventory.difference(&term_names(tag)).copied().collect();
            if missing.is_empty() {
                full += 1;
            } else {
                assert!(!EXTENDED || PARTIAL.contains(&tag), "{tag}: {missing:?}");
            }
        }
        assert_eq!(full, if EXTENDED { 58 } else { 7 });
    }

    #[test]
    fn tables_join_on_exact_tags() {
        let tags = locale_tags();
        assert_eq!(tags.len(), 60);
        assert!(tags.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(locale_xml("EN-us").is_none());
        assert!(page_labels("en").is_none());
        assert_eq!(
            page_labels("en-US"),
            Some(vec!["page", "pages", "p.", "pp."])
        );
        assert_eq!(
            page_labels("de-DE"),
            Some(vec!["Seite", "Seiten", "S.", "S."])
        );
        assert_eq!(page_labels("zh-TW"), Some(vec!["頁"; 4]));
        for &tag in tags {
            assert_eq!(
                page_labels(tag).map(|labels| labels.len()),
                Some(4),
                "{tag}"
            );
            let xml = locale_xml(tag).unwrap_or_default();
            assert!(xml.contains(&format!("xml:lang=\"{tag}\"")));
            assert!(xml.ends_with("</terms></locale>"));
            assert_eq!(xml.contains("<date form=\"text\""), has_dates(tag));
        }
    }

    #[test]
    fn observed_terms_are_those_of_pandoc_3_14() {
        let term = |tag: &str, text: &str| {
            let xml = locale_xml(tag).unwrap_or_default();
            assert!(xml.contains(text), "{tag}: {text}\n{xml}");
        };
        term("de-DE", "Hrsg.\u{a0}u. Übers.");
        term("fi-FI", "<multiple>ss.</multiple>");
        term(
            "ja-JP",
            "<single>ページ</single><multiple>ページ</multiple>",
        );
        term("uk-UA", "<single>С.</single><multiple>С.</multiple>");
    }

    #[test]
    fn term_rows_have_unique_keys_and_known_options() {
        let mut keys = BTreeSet::new();
        let base = table("terms.tsv");
        let extended = table("terms-extended.tsv");
        for row in base.lines().chain(extended.lines()) {
            assert_eq!(row.split('\t').count(), 9, "{row}");
        }
        let replaced: BTreeSet<_> = rows::<9>(extended).map(|[tag, ..]| tag).collect();
        assert_eq!(replaced.len() + CORE.len(), 60);
        let mut expected_count = 0usize;
        for [
            tag,
            name,
            form,
            single,
            multiple,
            gender,
            gender_form,
            matching,
            source,
        ] in rows::<9>(base)
            .filter(|[tag, ..]| !EXTENDED || !replaced.contains(tag))
            .chain(rows::<9>(extended).filter(|_| EXTENDED))
        {
            expected_count += 1;
            assert!(locale_tags().contains(&tag), "{tag}");
            assert!(!name.is_empty(), "{tag}");
            assert!(
                !single.is_empty() || (matches!(name, "author" | "ordinal") && multiple.is_empty()),
                "{tag} {name}"
            );
            assert!(keys.insert((tag, name, form, gender, gender_form, matching)));
            assert!(["long", "short", "verb", "verb-short", "symbol"].contains(&form));
            assert!(["", "masculine", "feminine"].contains(&gender));
            assert!(["", "masculine", "feminine"].contains(&gender_form));
            assert!(["", "last-digit", "last-two-digits", "whole-number"].contains(&matching));
            assert!(["linguistic", "style-manual", "observed", "cldr"].contains(&source));
            assert!(
                EXTENDED || CORE.contains(&tag) || name == "page",
                "{tag} {name}"
            );
        }
        assert_eq!(csl_terms().rows.len(), expected_count);
        for row in locales().lines().skip(1) {
            assert_eq!(row.split('\t').count(), 6, "{row}");
        }
        for [tag, quote, ordinal, text, numeric, source] in rows::<6>(locales()) {
            assert!(["linguistic", "style-manual", "observed", "cldr"].contains(&source));
            let full = has_dates(tag);
            assert_eq!(["true", "false"].contains(&quote), full, "{tag}");
            assert_eq!(["true", "false"].contains(&ordinal), full, "{tag}");
            assert_eq!(!text.is_empty() && !numeric.is_empty(), full, "{tag}");
        }
    }

    #[test]
    fn escapes_markup_in_terms_and_date_affixes() {
        let mut xml = String::new();
        escape(&mut xml, "<&>\"'");
        assert_eq!(xml, "&lt;&amp;&gt;&quot;&apos;");
        xml.clear();
        assert_eq!(
            date(&mut xml, "text", "< {day:ordinal} & {month:long}"),
            Some(())
        );
        assert_eq!(
            xml,
            "<date form=\"text\"><date-part name=\"day\" form=\"ordinal\" prefix=\"&lt; \" suffix=\" &amp; \"/><date-part name=\"month\" form=\"long\"/></date>"
        );
    }

    #[test]
    fn style_has_weavon_identity_and_rights() {
        assert!(default_style().contains("<id>urn:weavon:style:author-date</id>"));
        assert!(default_style().contains("<title>Weavon Author–Date</title>"));
        assert!(default_style().contains(">MIT OR Apache-2.0</rights>"));
        assert!(!default_style().to_ascii_lowercase().contains("by-sa"));
    }
}
