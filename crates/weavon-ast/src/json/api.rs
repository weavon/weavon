//! The `pandoc-api-version` of a JSON document, and the read of documents
//! that older versions of `pandoc-types` wrote.
//!
//! [`from_json`](super::from_json) accepts each version that starts with 1.23
//! or 1.24, as Pandoc does. A JSON filter that uses an older library can write
//! version 1.22. That version has no
//! `Figure` block, and it has a `Null` block. [`from_json_compat`] reads it.

use super::{JsonError, JsonValue, from_json_with_limit, parse_value, write_escaped_str};
use crate::{Attr, Block, Caption, Inline, PANDOC_API_VERSION, Pandoc};
use weavon_ast_core::json::reads_api_version;

/// The legacy `pandoc-api-version` written for Pandoc 2 JSON filters
/// (`--filter-api=1.22`).
pub const LEGACY_API_VERSION_1_22: [i64; 4] = [1, 22, 2, 1];

/// The relation of a `pandoc-api-version` to the version of this crate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApiCompatibility {
    /// A version that [`from_json`](super::from_json) reads: 1.23 or 1.24.
    Current,
    /// Version 1.22, which [`from_json_compat`] reads. The list is the
    /// version of the document.
    Legacy(Vec<i64>),
    /// Another version. The list is the version of the document.
    Unsupported(Vec<i64>),
    /// The version is not a non-empty list of integers, for example `null`
    /// or `"1.22"`. The text is the value as compact JSON.
    Malformed(String),
    /// The document has no version, or the text is not a JSON object.
    Missing,
}

/// Returns the relation of the `pandoc-api-version` of a JSON document to
/// the versions that this crate reads.
pub fn api_compatibility(text: &str, max_depth: usize) -> ApiCompatibility {
    let Ok(tape) = parse_value(text, max_depth) else {
        return ApiCompatibility::Missing;
    };
    let Some(value) = tape.root().lookup_last("pandoc-api-version") else {
        return ApiCompatibility::Missing;
    };
    let version: Option<Vec<i64>> = value
        .is_array()
        .then(|| {
            value
                .items()
                .map(|item| item.as_number_str()?.parse::<i64>().ok())
                .collect()
        })
        .flatten();
    match version {
        None => ApiCompatibility::Malformed(value.to_compact_json()),
        Some(version) if version.is_empty() => ApiCompatibility::Malformed(value.to_compact_json()),
        Some(version) if reads_api_version(&version) => ApiCompatibility::Current,
        Some(version) if version.starts_with(&[1, 22]) => ApiCompatibility::Legacy(version),
        Some(version) => ApiCompatibility::Unsupported(version),
    }
}

/// Returns a version as dotted text, for example `1.24`.
pub fn show_version(version: &[i64]) -> String {
    let parts: Vec<String> = version.iter().map(i64::to_string).collect();
    parts.join(".")
}

/// Reads a document of version 1.24, 1.23 or 1.22.
///
/// A document of version 1.22 changes to the form of version 1.24:
///
/// - A `Null` block goes away; version 1.24 has no `Null` block.
/// - A paragraph with only an image whose title starts with `fig:` (an
///   implicit figure of Pandoc 2) becomes a `Figure` block, as Pandoc 3
///   reads the same Markdown. The identifier of the image and its
///   `latex-placement` attribute move to the figure, the description
///   becomes the caption, and the title loses the `fig:` prefix. An `alt`
///   attribute becomes the description of the image.
///
/// The image keeps a copy of the caption, so an image in a note in the
/// caption of an image doubles at each level. The copies can add at most
/// one node for each byte of `text`; more copies give an error.
///
/// A document of another version gives the error of [`from_json`](super::from_json).
pub fn from_json_compat(text: &str, max_depth: usize) -> Result<Pandoc, JsonError> {
    if !matches!(
        api_compatibility(text, max_depth),
        ApiCompatibility::Legacy(_)
    ) {
        return from_json_with_limit(text, max_depth);
    }
    let tape = parse_value(text, max_depth)?;
    let mut out = String::with_capacity(text.len());
    upgrade(tape.root(), true, &mut out);
    let mut doc = from_json_with_limit(&out, max_depth)?;
    let mut budget = Some(text.len());
    crate::walk::walk_blocks_mut(&mut doc, |block| upgrade_figure(block, &mut budget));
    if budget.is_none() {
        return Err(JsonError::syntax(
            "The change of implicit figures to version 1.24 makes too many copies of \
             image captions."
                .to_owned(),
        ));
    }
    Ok(doc)
}

/// Writes a value as compact JSON without `Null` blocks. At the top level,
/// the version becomes [`PANDOC_API_VERSION`].
fn upgrade(value: JsonValue<'_>, top: bool, out: &mut String) {
    if value.is_object() {
        out.push('{');
        for (index, (key, item)) in value.entries().enumerate() {
            if index > 0 {
                out.push(',');
            }
            write_escaped_str(out, key);
            out.push(':');
            if top && key == "pandoc-api-version" {
                let parts: Vec<String> = PANDOC_API_VERSION.iter().map(i64::to_string).collect();
                out.push('[');
                out.push_str(&parts.join(","));
                out.push(']');
            } else {
                upgrade(item, false, out);
            }
        }
        out.push('}');
    } else if value.is_array() {
        out.push('[');
        let mut first = true;
        for item in value.items() {
            if is_null_block(item) {
                continue;
            }
            if !first {
                out.push(',');
            }
            first = false;
            upgrade(item, false, out);
        }
        out.push(']');
    } else {
        out.push_str(&value.to_compact_json());
    }
}

/// Returns `true` for `{"t":"Null"}`, the empty block of version 1.22.
fn is_null_block(value: JsonValue<'_>) -> bool {
    value.is_object()
        && value.lookup("t").and_then(|tag| tag.as_str()) == Some("Null")
        && value.lookup("c").is_none()
}

/// Makes an implicit figure of Pandoc 2 a `Figure` block. A copy of the
/// caption uses its node count from `budget`; `None` means that the budget
/// is used up, and then no block changes.
fn upgrade_figure(block: &mut Block, budget: &mut Option<usize>) {
    let Block::Para(inlines) = block else {
        return;
    };
    let [Inline::Image(image)] = inlines.as_mut_slice() else {
        return;
    };
    let Some(remaining) = *budget else {
        return;
    };
    let Some(title) = image.2.title.strip_prefix("fig:") else {
        return;
    };
    let title = crate::Text::new(title);
    // The first `alt` value is the description of the image and the first
    // `latex-placement` value moves to the figure. Each copy of the two
    // keys leaves the image, as in the Markdown reader of Pandoc 3.14.
    let first = |attr: &Attr, key: &str| {
        attr.attributes
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
    };
    let alt = first(&image.0, "alt");
    if alt.is_none() {
        // The image gets a copy of the caption.
        match remaining.checked_sub(node_count(&image.1)) {
            Some(left) => *budget = Some(left),
            None => {
                *budget = None;
                return;
            }
        }
    }
    let (mut attr, caption, mut target) = std::mem::take(&mut **image);
    target.title = title;
    let id = std::mem::take(&mut attr.id);
    let description = alt.map_or_else(|| caption.clone(), |alt| words(&alt));
    let placement = first(&attr, "latex-placement").map(|v| ("latex-placement".into(), v));
    let (caption_is_para, body_is_para) = match first(&attr, "weavon-figure-blocks").as_deref() {
        Some("para,para") => (true, true),
        Some("para,plain") => (true, false),
        Some("plain,para") => (false, true),
        _ => (false, false),
    };
    attr.attributes
        .retain(|(k, _)| k != "alt" && k != "latex-placement" && k != "weavon-figure-blocks");
    let caption = Caption {
        short: None,
        long: if caption.is_empty() {
            Vec::new()
        } else if caption_is_para {
            vec![Block::Para(caption)]
        } else {
            vec![Block::Plain(caption)]
        },
    };
    let body_inlines = vec![Inline::image(attr, description, target)];
    let body = if body_is_para {
        vec![Block::Para(body_inlines)]
    } else {
        vec![Block::Plain(body_inlines)]
    };
    *block = Block::Figure(Box::new((
        Attr::new(id, Vec::new(), placement.into_iter().collect()),
        caption,
        body,
    )));
}

/// Returns the number of blocks and inlines in `inlines`.
fn node_count(inlines: &Vec<Inline>) -> usize {
    struct Count(usize);
    impl crate::walk::Visitor for Count {
        fn inline(&mut self, _inline: &Inline) {
            self.0 += 1;
        }
        fn block(&mut self, _block: &Block) {
            self.0 += 1;
        }
    }
    let mut count = Count(0);
    crate::walk::query(inlines, &mut count);
    count.0
}

/// Splits `text` into words, with one space for each run of white space.
fn words(text: &str) -> Vec<Inline> {
    let mut out = Vec::new();
    for (k, word) in text.split([' ', '\t', '\n', '\r']).enumerate() {
        if k > 0 && out.last() != Some(&Inline::Space) {
            out.push(Inline::Space);
        }
        if !word.is_empty() {
            out.push(Inline::Str(word.into()));
        }
    }
    out
}

/// Serializes `doc` as Pandoc JSON with `pandoc-api-version` 1.22.2.1
/// ([`LEGACY_API_VERSION_1_22`]), downgrading every `Block::Figure` across
/// the entire document tree so `"t":"Figure"` never appears at any depth.
///
/// Pandoc API 1.22 has no `Figure` block type.
///
/// - A simple single-image `Figure` (body of one `Plain` or `Para` containing
///   a single `Image` with an empty identifier and no `alt` or
///   `latex-placement` attributes, no short caption, empty or single
///   `Plain`/`Para` long caption, figure attributes holding no classes and at
///   most `id` and one `latex-placement`, and an image description that matches
///   the caption or round-trips losslessly through `alt`) becomes an implicit
///   figure `Para([Image(...)])` whose target title is prefixed with `fig:`.
///   This is the lossless inverse of the 1.22 upgrade in [`from_json_compat`].
/// - Complex figures (multi-block figures, figure classes or extra attributes,
///   separate figure and image identifiers, rich image descriptions, or short
///   captions) downgrade one-way into `Div` containers with class `figure`
///   containing the downgraded body blocks followed by the downgraded long
///   caption blocks (short captions are omitted).
///
/// Delegates to the shared iterative encoder in `weavon-ast-core` so deeply
/// nested trees cannot overflow the stack.
pub fn to_json_v1_22(doc: &Pandoc) -> String {
    weavon_ast_core::json::to_json_v1_22(doc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MetaValue, Target};

    const BODY: &str = r#""meta":{},"blocks":[{"t":"Null"},{"t":"Para","c":[{"t":"Image","c":[["i",["c"],[]],[{"t":"Str","c":"cap"}],["a.png","fig:tt"]]}]},{"t":"Para","c":[{"t":"Str","c":"x"}]}]"#;

    fn check(version: &str) -> ApiCompatibility {
        let text = format!(r#"{{"pandoc-api-version":{version},"meta":{{}},"blocks":[]}}"#);
        api_compatibility(&text, 64)
    }

    #[test]
    fn versions_have_a_compatibility() {
        use ApiCompatibility::*;
        assert_eq!(check("[1,23,1,2]"), Current);
        assert_eq!(check("[1,23]"), Current);
        assert_eq!(check("[1,24]"), Current);
        assert_eq!(check("[1,22,2]"), Legacy(vec![1, 22, 2]));
        assert_eq!(check("[1,20]"), Unsupported(vec![1, 20]));
        assert_eq!(check("[2,0]"), Unsupported(vec![2, 0]));
        assert_eq!(check("[1]"), Unsupported(vec![1]));
        assert_eq!(api_compatibility("{}", 64), Missing);
        assert_eq!(api_compatibility("[", 64), Missing);
        assert_eq!(show_version(PANDOC_API_VERSION), "1.24");
    }

    #[test]
    fn a_malformed_version_keeps_its_json_text() {
        use ApiCompatibility::Malformed;
        assert_eq!(check("null"), Malformed("null".to_owned()));
        assert_eq!(check(r#""1.22""#), Malformed(r#""1.22""#.to_owned()));
        assert_eq!(check("[]"), Malformed("[]".to_owned()));
        assert_eq!(check(r#"[1,"x"]"#), Malformed(r#"[1,"x"]"#.to_owned()));
    }

    #[test]
    fn a_legacy_document_loses_null_blocks_and_gets_figures() {
        let text = format!(r#"{{"pandoc-api-version":[1,22],{BODY}}}"#);
        assert!(super::super::from_json(&text).is_err());
        let doc = from_json_compat(&text, 64).unwrap_or_default();
        let expected = r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Figure","c":[["i",[],[]],[null,[{"t":"Plain","c":[{"t":"Str","c":"cap"}]}]],[{"t":"Plain","c":[{"t":"Image","c":[["",["c"],[]],[{"t":"Str","c":"cap"}],["a.png","tt"]]}]}]]},{"t":"Para","c":[{"t":"Str","c":"x"}]}]}"#;
        assert_eq!(super::super::to_json(&doc), expected);
    }

    #[test]
    fn a_current_document_stays_as_it_is() {
        // A `Null` block is an error in version 1.23, as in Pandoc.
        let text = format!(r#"{{"pandoc-api-version":[1,23],{BODY}}}"#);
        assert_eq!(
            from_json_compat(&text, 64).map_err(|e| e.to_string()),
            super::super::from_json(&text).map_err(|e| e.to_string())
        );
        let text = r#"{"pandoc-api-version":[1,23,1],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Image","c":[["",[],[]],[],["a.png","fig:"]]}]}]}"#;
        let doc = from_json_compat(text, 64).unwrap_or_default();
        assert!(matches!(doc.blocks.as_slice(), [Block::Para(_)]));
    }

    #[test]
    fn an_unsupported_version_gives_the_pandoc_error() {
        let text = r#"{"pandoc-api-version":[1,20],"meta":{},"blocks":[]}"#;
        let error = from_json_compat(text, 64)
            .map(|_| ())
            .map_err(|e| e.to_string());
        assert_eq!(
            error,
            Err("Error in $: Incompatible API versions: encoded with [1,20] but attempted to decode with [1,24].".to_owned())
        );
    }

    #[test]
    fn a_legacy_figure_moves_alt_and_latex_placement_as_pandoc_does() {
        let text = r#"{"pandoc-api-version":[1,22],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Image","c":[["i",[],[["alt","the  alt"],["latex-placement","ht"],["k","v"],["alt","2"]]],[{"t":"Str","c":"cap"}],["a.png","fig:"]]}]}]}"#;
        let doc = from_json_compat(text, 64).unwrap_or_default();
        let expected = r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Figure","c":[["i",[],[["latex-placement","ht"]]],[null,[{"t":"Plain","c":[{"t":"Str","c":"cap"}]}]],[{"t":"Plain","c":[{"t":"Image","c":[["",[],[["k","v"]]],[{"t":"Str","c":"the"},{"t":"Space"},{"t":"Str","c":"alt"}],["a.png",""]]}]}]]}]}"#;
        assert_eq!(super::super::to_json(&doc), expected);
    }

    /// An image in a note in the caption of an image, `levels` deep.
    fn nested_figures(levels: usize) -> String {
        let mut inlines = r#"{"t":"Str","c":"x"}"#.to_owned();
        for _ in 0..levels {
            let image = format!(
                r#"{{"t":"Image","c":[["",[],[]],[{{"t":"Str","c":"a"}},{inlines}],["a.png","fig:"]]}}"#
            );
            inlines = format!(r#"{{"t":"Note","c":[{{"t":"Para","c":[{image}]}}]}}"#);
        }
        format!(
            r#"{{"pandoc-api-version":[1,22],"meta":{{}},"blocks":[{{"t":"Para","c":[{{"t":"Str","c":"y"}},{inlines}]}}]}}"#
        )
    }

    #[test]
    fn nested_legacy_figures_have_a_copy_budget() {
        // A few levels fit in the budget: each level doubles the tree.
        let text = nested_figures(4);
        let doc = from_json_compat(&text, 256).unwrap_or_default();
        let mut figures = 0;
        crate::walk::query_blocks(&doc, |block| {
            figures += usize::from(matches!(block, Block::Figure(_)))
        });
        assert_eq!(figures, (1 << 4) - 1);
        // 40 levels would give 2^40 nodes. The budget stops the copies early.
        let text = nested_figures(40);
        let error = from_json_compat(&text, 512)
            .map(|_| ())
            .map_err(|e| e.to_string());
        assert_eq!(
            error,
            Err("The change of implicit figures to version 1.24 makes too many copies of image captions.".to_owned())
        );
    }

    #[test]
    fn to_json_v1_22_writes_legacy_version_header_and_round_trips_simple_figure() {
        let doc = Pandoc {
            meta: Default::default(),
            blocks: vec![Block::figure(
                Attr::new("fig1", vec![], vec![]),
                Caption {
                    short: None,
                    long: vec![Block::Plain(vec![Inline::Str("Cap".into())])],
                },
                vec![Block::Plain(vec![Inline::image(
                    Attr::new(
                        "",
                        vec!["wide".into()],
                        vec![("width".into(), "50%".into())],
                    ),
                    vec![Inline::Str("Cap".into())],
                    Target::new("a.png", "tt"),
                )])],
            )],
        };
        let json_1_22 = to_json_v1_22(&doc);
        assert!(json_1_22.starts_with(r#"{"pandoc-api-version":[1,22,2,1],"#));
        assert!(!json_1_22.contains(r#""t":"Figure""#), "{json_1_22}");
        assert!(json_1_22.contains(r#""fig:tt""#), "{json_1_22}");
        assert_eq!(
            api_compatibility(&json_1_22, 64),
            ApiCompatibility::Legacy(LEGACY_API_VERSION_1_22.to_vec())
        );
        let round_tripped = from_json_compat(&json_1_22, 64).unwrap_or_default();
        assert_eq!(round_tripped, doc);
    }

    #[test]
    fn to_json_v1_22_round_trips_alt_and_latex_placement() {
        let doc = Pandoc {
            meta: Default::default(),
            blocks: vec![Block::figure(
                Attr::new(
                    "fig-alt",
                    vec![],
                    vec![("latex-placement".into(), "ht".into())],
                ),
                Caption {
                    short: None,
                    long: vec![Block::Plain(vec![Inline::Str("Caption".into())])],
                },
                vec![Block::Plain(vec![Inline::image(
                    Attr::new("", vec![], vec![("k".into(), "v".into())]),
                    vec![
                        Inline::Str("the".into()),
                        Inline::Space,
                        Inline::Str("alt".into()),
                    ],
                    Target::new("a.png", ""),
                )])],
            )],
        };
        let json_1_22 = to_json_v1_22(&doc);
        assert!(!json_1_22.contains(r#""t":"Figure""#), "{json_1_22}");
        assert!(
            json_1_22.contains(r#"["latex-placement","ht"]"#),
            "{json_1_22}"
        );
        assert!(json_1_22.contains(r#"["alt","the alt"]"#), "{json_1_22}");
        assert!(json_1_22.contains(r#""fig:""#), "{json_1_22}");
        let round_tripped = from_json_compat(&json_1_22, 64).unwrap_or_default();
        assert_eq!(round_tripped, doc);
    }

    #[test]
    fn to_json_v1_22_preserves_separate_figure_and_image_ids_via_div() {
        for fig_id in ["fig-id", ""] {
            let doc = Pandoc {
                meta: Default::default(),
                blocks: vec![Block::figure(
                    Attr::new(fig_id, vec![], vec![]),
                    Caption {
                        short: None,
                        long: vec![Block::Plain(vec![Inline::Str("Cap".into())])],
                    },
                    vec![Block::Plain(vec![Inline::image(
                        Attr::new("img-id", vec![], vec![]),
                        vec![Inline::Str("Cap".into())],
                        Target::new("a.png", ""),
                    )])],
                )],
            };
            let json_1_22 = to_json_v1_22(&doc);
            assert!(!json_1_22.contains(r#""t":"Figure""#), "{json_1_22}");
            assert!(json_1_22.contains(r#""t":"Div""#), "{json_1_22}");
            assert!(json_1_22.contains(r#""img-id""#), "{json_1_22}");
            let round_tripped = from_json_compat(&json_1_22, 64).unwrap_or_default();
            match round_tripped.blocks.as_slice() {
                [Block::Div(div)] => {
                    assert_eq!(div.0.id.as_str(), fig_id);
                    assert!(div.0.has_class("figure"));
                    assert!(matches!(
                        div.1.as_slice(),
                        [Block::Plain(inlines), Block::Plain(_)]
                            if matches!(
                                inlines.as_slice(),
                                [Inline::Image(img)] if img.0.id.as_str() == "img-id"
                            )
                    ));
                }
                other => panic!("expected Div fallback, got {other:?}"),
            }
        }
    }

    #[test]
    fn to_json_v1_22_round_trips_empty_description_with_non_empty_caption() {
        let doc = Pandoc {
            meta: Default::default(),
            blocks: vec![Block::figure(
                Attr::new("fig-empty-alt", vec![], vec![]),
                Caption {
                    short: None,
                    long: vec![Block::Plain(vec![Inline::Str("Visible".into())])],
                },
                vec![Block::Plain(vec![Inline::image(
                    Attr::default(),
                    vec![],
                    Target::new("a.png", ""),
                )])],
            )],
        };
        let json_1_22 = to_json_v1_22(&doc);
        assert!(!json_1_22.contains(r#""t":"Figure""#), "{json_1_22}");
        assert!(json_1_22.contains(r#"["alt",""]"#), "{json_1_22}");
        let round_tripped = from_json_compat(&json_1_22, 64).unwrap_or_default();
        assert_eq!(round_tripped, doc);
    }

    #[test]
    fn to_json_v1_22_uses_div_for_rich_description_with_note_and_nested_figure() {
        let nested_fig = Block::figure(
            Attr::new("nested", vec![], vec![]),
            Caption {
                short: None,
                long: vec![Block::Plain(vec![Inline::Str("Inner".into())])],
            },
            vec![Block::Plain(vec![Inline::image(
                Attr::default(),
                vec![Inline::Str("Inner".into())],
                Target::new("inner.png", ""),
            )])],
        );
        let doc = Pandoc {
            meta: Default::default(),
            blocks: vec![Block::figure(
                Attr::new("outer", vec![], vec![]),
                Caption {
                    short: None,
                    long: vec![Block::Plain(vec![Inline::Str("Cap".into())])],
                },
                vec![Block::Plain(vec![Inline::image(
                    Attr::default(),
                    vec![
                        Inline::Emph(vec![Inline::Str("Alt".into())]),
                        Inline::Note(vec![nested_fig.clone()]),
                    ],
                    Target::new("outer.png", ""),
                )])],
            )],
        };
        let json_1_22 = to_json_v1_22(&doc);
        assert!(!json_1_22.contains(r#""t":"Figure""#), "{json_1_22}");
        assert!(json_1_22.contains(r#""t":"Div""#), "{json_1_22}");
        assert!(json_1_22.contains(r#""t":"Note""#), "{json_1_22}");
        assert!(json_1_22.contains(r#""inner.png""#), "{json_1_22}");
        let round_tripped = from_json_compat(&json_1_22, 64).unwrap_or_default();
        let mut saw_nested_figure = false;
        crate::walk::query_blocks(&round_tripped, |block| {
            if *block == nested_fig {
                saw_nested_figure = true;
            }
        });
        assert!(
            saw_nested_figure,
            "nested figure inside note was lost: {round_tripped:?}"
        );
    }

    #[test]
    fn to_json_v1_22_round_trips_literal_fig_prefix_in_title() {
        let doc = Pandoc {
            meta: Default::default(),
            blocks: vec![Block::figure(
                Attr::new("fig-title", vec![], vec![]),
                Caption {
                    short: None,
                    long: vec![Block::Plain(vec![Inline::Str("Cap".into())])],
                },
                vec![Block::Plain(vec![Inline::image(
                    Attr::default(),
                    vec![Inline::Str("Cap".into())],
                    Target::new("a.png", "fig:original"),
                )])],
            )],
        };
        let json_1_22 = to_json_v1_22(&doc);
        assert!(!json_1_22.contains(r#""t":"Figure""#), "{json_1_22}");
        assert!(json_1_22.contains(r#""fig:fig:original""#), "{json_1_22}");
        let round_tripped = from_json_compat(&json_1_22, 64).unwrap_or_default();
        assert_eq!(round_tripped, doc);
    }

    #[test]
    fn to_json_v1_22_uses_div_when_image_has_alt_or_latex_placement_attr() {
        for key in ["alt", "latex-placement"] {
            let doc = Pandoc {
                meta: Default::default(),
                blocks: vec![Block::figure(
                    Attr::default(),
                    Caption {
                        short: None,
                        long: vec![Block::Plain(vec![Inline::Str("Cap".into())])],
                    },
                    vec![Block::Plain(vec![Inline::image(
                        Attr::new("", vec![], vec![(key.into(), "keep".into())]),
                        vec![Inline::Str("Cap".into())],
                        Target::new("a.png", ""),
                    )])],
                )],
            };
            let json_1_22 = to_json_v1_22(&doc);
            assert!(json_1_22.contains(r#""t":"Div""#), "{json_1_22}");
            assert!(!json_1_22.contains(r#""t":"Figure""#), "{json_1_22}");
        }
    }

    #[test]
    fn to_json_v1_22_downgrades_complex_and_nested_figures_everywhere() {
        use crate::{Cell, ListAttributes, Row, Table, TableBody, TableFoot, TableHead};

        let simple = Block::figure(
            Attr::new("inner", vec![], vec![]),
            Caption {
                short: None,
                long: vec![Block::Plain(vec![Inline::Str("Inner".into())])],
            },
            vec![Block::Para(vec![Inline::image(
                Attr::default(),
                vec![Inline::Str("Inner".into())],
                Target::new("inner.png", ""),
            )])],
        );
        let complex = Block::figure(
            Attr::new(
                "complex",
                vec!["custom".into()],
                vec![("role".into(), "img".into())],
            ),
            Caption {
                short: Some(vec![Inline::Str("Short".into())]),
                long: vec![
                    Block::Para(vec![Inline::Str("Long".into())]),
                    simple.clone(),
                ],
            },
            vec![
                Block::Para(vec![Inline::Str("First".into())]),
                simple.clone(),
            ],
        );
        let note_with_fig = Block::Para(vec![Inline::Note(vec![simple.clone()])]);
        let table = Block::Table(Box::new(Table {
            attr: Attr::default(),
            caption: Caption {
                short: Some(vec![Inline::Note(vec![simple.clone()])]),
                long: vec![simple.clone()],
            },
            col_specs: vec![].into(),
            head: TableHead {
                attr: Attr::default(),
                rows: vec![Row {
                    attr: Attr::default(),
                    cells: vec![Cell {
                        content: vec![simple.clone()],
                        ..Default::default()
                    }],
                }],
            },
            bodies: vec![TableBody {
                head: vec![Row {
                    attr: Attr::default(),
                    cells: vec![Cell {
                        content: vec![simple.clone()],
                        ..Default::default()
                    }],
                }],
                body: vec![Row {
                    attr: Attr::default(),
                    cells: vec![Cell {
                        content: vec![complex.clone()],
                        ..Default::default()
                    }],
                }],
                ..Default::default()
            }],
            foot: TableFoot {
                attr: Attr::default(),
                rows: vec![Row {
                    attr: Attr::default(),
                    cells: vec![Cell {
                        content: vec![simple.clone()],
                        ..Default::default()
                    }],
                }],
            },
        }));
        let mut meta = crate::OrderedMap::new();
        meta.insert("m".into(), MetaValue::MetaBlocks(vec![simple.clone()]));
        let doc = Pandoc {
            meta: crate::Meta(meta),
            blocks: vec![
                complex,
                Block::BlockQuote(vec![simple.clone()]),
                Block::BulletList(vec![vec![simple.clone()]]),
                Block::ordered_list(ListAttributes::default(), vec![vec![simple.clone()]]),
                Block::DefinitionList(vec![(
                    vec![Inline::Note(vec![simple.clone()])],
                    vec![vec![simple.clone()]],
                )]),
                Block::div(Attr::default(), vec![simple]),
                note_with_fig,
                table,
            ],
        };

        let json_1_22 = to_json_v1_22(&doc);
        assert!(json_1_22.starts_with(r#"{"pandoc-api-version":[1,22,2,1],"#));
        assert!(
            !json_1_22.contains(r#""t":"Figure""#),
            "1.22 JSON must never contain a Figure tag: {json_1_22}"
        );
        // Complex figure became a Div with class "figure" preserved alongside "custom"
        // and omits caption.short from visible body blocks.
        assert!(json_1_22.contains(r#"["complex",["custom","figure"],[["role","img"]]]"#));
        assert!(
            !json_1_22.contains(r#""c":"Short""#),
            "Div fallback must not inject caption.short into body text: {json_1_22}"
        );
        // The downgraded 1.22 JSON parses cleanly back through `from_json_compat`.
        let parsed = from_json_compat(&json_1_22, 128);
        assert!(parsed.is_ok(), "failed to parse 1.22 JSON: {parsed:?}");
    }

    #[test]
    fn to_json_v1_22_handles_deeply_nested_figures_without_stack_overflow() {
        let mut block = Block::figure(
            Attr::new("leaf", vec![], vec![]),
            Caption::default(),
            vec![Block::Plain(vec![Inline::image(
                Attr::default(),
                vec![],
                Target::new("leaf.png", ""),
            )])],
        );
        for _ in 0..300 {
            block = Block::figure(Attr::default(), Caption::default(), vec![block]);
        }
        let doc = Pandoc {
            meta: Default::default(),
            blocks: vec![block],
        };
        let json_1_22 = to_json_v1_22(&doc);
        assert!(!json_1_22.contains(r#""t":"Figure""#));
        assert!(json_1_22.starts_with(r#"{"pandoc-api-version":[1,22,2,1],"#));
    }

    #[test]
    fn to_json_v1_22_matches_to_json_on_non_figure_nodes() {
        let doc = super::super::from_json(
            r#"{"pandoc-api-version":[1,24],"meta":{"a":{"t":"MetaBool","c":true},"b":{"t":"MetaList","c":[{"t":"MetaString","c":"s"}]}},"blocks":[{"t":"Para","c":[{"t":"Cite","c":[[{"citationId":"k","citationPrefix":[{"t":"Str","c":"p"}],"citationSuffix":[{"t":"Str","c":"s"}],"citationMode":{"t":"NormalCitation"},"citationNoteNum":1,"citationHash":2}],[{"t":"Str","c":"[@k]"}]]},{"t":"Space"},{"t":"Link","c":[["",[],[]],[{"t":"Emph","c":[{"t":"Str","c":"a"}]}],["https://x.test","t"]]}]},{"t":"Table","c":[["",[],[]],[[{"t":"Str","c":"s"}],[]],[[{"t":"AlignLeft"},{"t":"ColWidth","c":0.25}]],[["th",[],[]],[[["",[],[]],[[["",[],[]],{"t":"AlignDefault"},1,2,[{"t":"Plain","c":[]}]]]]]],[[["tb",[],[]],1,[],[[["",[],[]],[]]]]],[["tf",[],[]],[]]]}]}"#,
        )
        .unwrap_or_default();
        let expected = super::super::to_json(&doc).replacen("[1,24]", "[1,22,2,1]", 1);
        assert_eq!(to_json_v1_22(&doc), expected);
    }

    #[test]
    fn from_json_compat_strips_null_blocks_in_nested_containers() {
        let text = r#"{"pandoc-api-version":[1,22,2,1],"meta":{},"blocks":[{"t":"Null"},{"t":"BlockQuote","c":[{"t":"Null"},{"t":"Para","c":[{"t":"Str","c":"ok"}]}]},{"t":"Div","c":[["d",[],[]],[{"t":"Null"}]]}]}"#;
        let doc = from_json_compat(text, 64).unwrap_or_default();
        assert_eq!(
            doc.blocks,
            vec![
                Block::BlockQuote(vec![Block::Para(vec![Inline::Str("ok".into())])]),
                Block::div(Attr::new("d", vec![], vec![]), vec![]),
            ]
        );
    }

    #[test]
    fn to_json_v1_22_preserves_para_and_plain_in_simple_figures() {
        let exact_repro = r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Figure","c":[["fig",[],[]],[null,[{"t":"Para","c":[{"t":"Str","c":"A"}]}]],[{"t":"Para","c":[{"t":"Image","c":[["",[],[]],[{"t":"Str","c":"A"}],["a.png",""]]}]}]]}]}"#;
        let doc = super::super::from_json(exact_repro).unwrap_or_default();
        let json_1_22 = to_json_v1_22(&doc);
        assert!(!json_1_22.contains(r#""t":"Figure""#), "{json_1_22}");
        let round_tripped = from_json_compat(&json_1_22, 64).unwrap_or_default();
        assert_eq!(super::super::to_json(&round_tripped), exact_repro);

        for (cap_para, body_para) in [(false, false), (true, false), (false, true), (true, true)] {
            let cap_inlines = vec![Inline::Str("Cap".into())];
            let body_inlines = vec![Inline::image(
                Attr::default(),
                vec![Inline::Str("Cap".into())],
                Target::new("a.png", ""),
            )];
            let doc = Pandoc {
                meta: Default::default(),
                blocks: vec![Block::figure(
                    Attr::new("f", vec![], vec![]),
                    Caption {
                        short: None,
                        long: vec![if cap_para {
                            Block::Para(cap_inlines)
                        } else {
                            Block::Plain(cap_inlines)
                        }],
                    },
                    vec![if body_para {
                        Block::Para(body_inlines)
                    } else {
                        Block::Plain(body_inlines)
                    }],
                )],
            };
            let json_1_22 = to_json_v1_22(&doc);
            assert!(!json_1_22.contains(r#""t":"Figure""#), "{json_1_22}");
            if !cap_para && !body_para {
                assert!(
                    !json_1_22.contains("weavon-figure-blocks"),
                    "Plain/Plain figures must omit internal marker: {json_1_22}"
                );
            }
            let round_tripped = from_json_compat(&json_1_22, 64).unwrap_or_default();
            assert_eq!(round_tripped, doc);
        }

        // A user-supplied `weavon-figure-blocks` attribute takes the Div fallback.
        let user_attr_doc = Pandoc {
            meta: Default::default(),
            blocks: vec![Block::figure(
                Attr::new("u", vec![], vec![]),
                Caption::default(),
                vec![Block::Para(vec![Inline::image(
                    Attr::new(
                        "",
                        vec![],
                        vec![("weavon-figure-blocks".into(), "custom".into())],
                    ),
                    vec![],
                    Target::new("a.png", ""),
                )])],
            )],
        };
        let json_1_22 = to_json_v1_22(&user_attr_doc);
        assert!(json_1_22.contains(r#""t":"Div""#), "{json_1_22}");
        assert!(json_1_22.contains(r#"["weavon-figure-blocks","custom"]"#));
    }
}
