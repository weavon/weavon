//! Citation Style Language (CSL) data that Weavon embeds.

use std::sync::OnceLock;

use crate::blob;

/// Returns the Weavon Author–Date style in CSL XML.
///
/// The style is compressed in the program and decompressed at the first call.
pub fn default_style() -> &'static str {
    blob::text(blob::CSL_STYLE)
}

/// Returns the tags of all embedded CSL locales, in sorted order.
pub fn locale_tags() -> &'static [&'static str] {
    static TAGS: OnceLock<Vec<&'static str>> = OnceLock::new();
    TAGS.get_or_init(|| blob::text(blob::CSL_TAGS).split('\n').collect())
}

struct Term {
    attributes: &'static str,
    single: &'static str,
    plural: Option<Plural>,
}

struct Plural {
    start_of_single: &'static str,
    rest: &'static str,
}

fn locale_index(tag: &str) -> Option<usize> {
    locale_tags().binary_search(&tag).ok()
}

fn terms(locale: usize) -> Option<impl Iterator<Item = Term>> {
    let (keys, cells) = blob::text(blob::CSL_TERMS + locale).split_once('\n')?;
    let attributes: Vec<&str> = blob::text(blob::CSL_ATTRIBUTES).split('\n').collect();
    let terms = keys
        .chars()
        .zip(cells.split('\n'))
        .filter_map(move |(key, cell)| {
            let attributes = attributes.get(key as usize - blob::CSL_NUMBER_BASE)?;
            let (single, plural) = match cell.split_once('\t') {
                Some((single, plural)) => {
                    let mut rest = plural.chars();
                    let dropped = rest.next()? as usize - blob::CSL_NUMBER_BASE;
                    let plural = Plural {
                        start_of_single: single.get(..single.len() - dropped)?,
                        rest: rest.as_str(),
                    };
                    (single, Some(plural))
                }
                None => (cell, None),
            };
            Some(Term {
                attributes,
                single,
                plural,
            })
        });
    Some(terms)
}

/// Returns the singular and plural page labels, in long then short form.
///
/// Identical labels can occur more than once. Returns `None` if the exact tag
/// has no page terms.
pub fn page_labels(tag: &str) -> Option<Vec<&'static str>> {
    let mut labels = Vec::new();
    for term in terms(locale_index(tag)?)? {
        if term.attributes.starts_with(" name=\"page\"") {
            labels.push(term.single);
            labels.push(term.plural.map_or(term.single, |plural| plural.rest));
        }
    }
    (!labels.is_empty()).then_some(labels)
}

/// Builds CSL locale XML for the exact tag. Returns `None` for an unknown tag.
pub fn locale_xml(tag: &str) -> Option<String> {
    let index = locale_index(tag)?;
    let head = blob::text(blob::CSL_HEADS).split('\n').nth(index)?;
    let start = "<locale xmlns=\"http://purl.org/net/xbiblio/csl\" version=\"1.0\" xml:lang=\"";
    let mut xml = crate::concat3(start, tag, head);
    for term in terms(index)? {
        crate::push3(&mut xml, "<term", term.attributes, ">");
        if let Some(plural) = term.plural {
            xml.push_str("<single>");
            escape(&mut xml, term.single);
            xml.push_str("</single><multiple>");
            escape(&mut xml, plural.start_of_single);
            escape(&mut xml, plural.rest);
            xml.push_str("</multiple>");
        } else {
            escape(&mut xml, term.single);
        }
        xml.push_str("</term>");
    }
    xml.push_str("</terms></locale>");
    Some(xml)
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

    fn rows<const N: usize>(table: &'static str) -> impl Iterator<Item = [&'static str; N]> {
        table
            .lines()
            .skip(1)
            .map(|line| <[&str; N]>::try_from(line.split('\t').collect::<Vec<_>>()).unwrap())
    }

    fn term_names(tag: &str) -> BTreeSet<&'static str> {
        terms(locale_index(tag).unwrap())
            .unwrap()
            .map(|term| term.attributes.split('"').nth(1).unwrap())
            .collect()
    }

    #[test]
    fn full_locales_have_every_term() {
        // English and French give single ordinal numbers their own suffixes.
        let mut inventory = term_names("en-US");
        inventory.retain(|name| !name.starts_with("ordinal-"));
        let partial: Vec<_> = locale_tags()
            .iter()
            .filter_map(|tag| {
                let missing: Vec<_> = inventory.difference(&term_names(tag)).copied().collect();
                (!missing.is_empty()).then_some((tag, missing))
            })
            .collect();
        let expected = if EXTENDED { 0 } else { 53 };
        assert_eq!(partial.len(), expected, "{partial:?}");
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
    fn observed_terms_are_those_of_pandoc_3_15() {
        let term = |tag: &str, text: &str| {
            let xml = locale_xml(tag).unwrap_or_default();
            assert!(xml.contains(text), "{tag}: {text}\n{xml}");
        };
        term("de-DE", "Hrsg.\u{a0}u. Übers.");
        term(
            "es-ES",
            "<term name=\"accessed\" form=\"long\">consultado</term>",
        );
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
        let count: usize = (0..locale_tags().len())
            .map(|locale| terms(locale).unwrap().count())
            .sum();
        assert_eq!(count, expected_count);
        let locales = if EXTENDED {
            "locales-extended.tsv"
        } else {
            "locales.tsv"
        };
        for [tag, quote, ordinal, text, numeric, source] in rows::<6>(table(locales)) {
            assert!(["linguistic", "style-manual", "observed", "cldr"].contains(&source));
            let full = has_dates(tag);
            assert_eq!(["true", "false"].contains(&quote), full, "{tag}");
            assert_eq!(["true", "false"].contains(&ordinal), full, "{tag}");
            assert_eq!(!text.is_empty() && !numeric.is_empty(), full, "{tag}");
        }
    }

    #[test]
    fn escapes_markup_in_terms() {
        let mut xml = String::new();
        escape(&mut xml, "<&>\"'");
        assert_eq!(xml, "&lt;&amp;&gt;&quot;&apos;");
    }

    #[test]
    fn a_locale_starts_with_its_options_and_dates() {
        let head = concat!(
            r#"<locale xmlns="http://purl.org/net/xbiblio/csl" version="1.0" xml:lang="de-DE">"#,
            r#"<style-options punctuation-in-quote="false" limit-day-ordinals-to-day-1="false"/>"#,
            r#"<date form="text"><date-part name="day" suffix=". "/>"#,
            r#"<date-part name="month" form="long" suffix=" "/><date-part name="year"/></date>"#,
            r#"<date form="numeric"><date-part name="day" form="numeric-leading-zeros" suffix="."/>"#,
            r#"<date-part name="month" form="numeric-leading-zeros" suffix="."/>"#,
            r#"<date-part name="year"/></date><terms><term name="#,
        );
        let xml = locale_xml("de-DE").unwrap();
        assert!(xml.starts_with(head), "{xml}");
    }

    #[test]
    fn style_has_weavon_identity_and_rights() {
        assert!(default_style().contains("<id>urn:weavon:style:author-date</id>"));
        assert!(default_style().contains("<title>Weavon Author–Date</title>"));
        assert!(default_style().contains(">MIT OR Apache-2.0</rights>"));
        assert!(!default_style().to_ascii_lowercase().contains("by-sa"));
    }
}
