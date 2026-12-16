#![cfg(feature = "format-markdown")]

use weavon_ast::walk::query_inlines;
use weavon_core::{CompatMode, ReaderOptions, default_extensions};

use super::*;

fn read(text: &str) -> (Pandoc, Context) {
    let mut context = Context::pure().with_compat(CompatMode::Native);
    let mut options = ReaderOptions::default();
    options.extensions = default_extensions("markdown");
    let doc = weavon_markdown::read_markdown(text, "", &options, &mut context).unwrap();
    (doc, context)
}

fn resolve(text: &str, options: CrossrefOptions) -> (Pandoc, Context, CrossrefStats) {
    let (mut doc, mut context) = read(text);
    let stats = resolve_crossrefs(&mut doc, &options, &mut context).unwrap();
    (doc, context, stats)
}

/// Returns each link as (text, url) in document order.
fn links(doc: &Pandoc) -> Vec<(String, String)> {
    let mut out = Vec::new();
    query_inlines(doc, |inline| {
        if let Inline::Link(b) = inline {
            let (_, children, target) = &**b;
            out.push((stringify(children), target.url.to_string()));
        }
    });
    out
}

fn cites(doc: &Pandoc) -> Vec<String> {
    let mut out = Vec::new();
    query_inlines(doc, |inline| {
        if let Inline::Cite(b) = inline {
            let (citations, _) = &**b;
            out.extend(citations.iter().map(|c| c.id.to_string()));
        }
    });
    out
}

const NBSP: char = '\u{a0}';

#[test]
fn figures_get_numbers_captions_and_links() {
    let (doc, context, stats) = resolve(
        "![First](a.png){#fig:a}\n\n![Second](b.png){#fig:b}\n\nSee @fig:b, @Fig:a and [-@fig:b].\n",
        CrossrefOptions::default(),
    );
    assert_eq!(stats.figures, 2);
    assert_eq!(stats.resolved, 3);
    let Block::Figure(bx) = &doc.blocks[1] else {
        panic!("{:?}", doc.blocks[1]);
    };
    let (attr, caption, _) = &**bx;
    assert_eq!(attr.id, "fig:b");
    assert_eq!(
        crate::util::stringify_blocks(&caption.long),
        format!("Figure{NBSP}2: Second")
    );
    assert_eq!(
        links(&doc),
        [
            (format!("fig.{NBSP}2"), "#fig:b".to_owned()),
            (format!("Figure{NBSP}1"), "#fig:a".to_owned()),
            ("2".to_owned(), "#fig:b".to_owned()),
        ]
    );
    assert!(context.diagnostics().is_empty());
}

#[test]
fn tables_listings_and_equations_are_numbered() {
    let text = "| a |\n|---|\n| 1 |\n\n: Values {#tbl:v}\n\n\
```{#lst:main .rust caption=\"Entry point\"}\nfn main() {}\n```\n\n\
$$E = mc^2$$ {#eq:energy}\n\n\
Use @tbl:v, @lst:main and @eq:energy.\n";
    let (doc, _, stats) = resolve(text, CrossrefOptions::default());
    assert_eq!((stats.tables, stats.listings, stats.equations), (1, 1, 1));
    let Block::Table(table) = &doc.blocks[0] else {
        panic!("{:?}", doc.blocks[0]);
    };
    assert_eq!(table.attr.id, "tbl:v");
    assert_eq!(
        crate::util::stringify_blocks(&table.caption.long),
        format!("Table{NBSP}1: Values")
    );
    assert_eq!(
        doc.blocks[1],
        Block::Para(vec![
            Inline::Str(format!("Listing{NBSP}1:").into()),
            Inline::Space,
            Inline::Str("Entry point".into()),
        ])
    );
    let Block::Para(inlines) = &doc.blocks[3] else {
        panic!("{:?}", doc.blocks[3]);
    };
    assert_eq!(
        inlines[0],
        Inline::span(
            Attr::new("eq:energy", vec![], vec![]),
            vec![Inline::Math(
                MathType::DisplayMath,
                "E = mc^2\\qquad(1)".into()
            )]
        )
    );
    assert_eq!(inlines.len(), 1);
    assert_eq!(
        links(&doc),
        [
            (format!("tbl.{NBSP}1"), "#tbl:v".to_owned()),
            (format!("lst.{NBSP}1"), "#lst:main".to_owned()),
            (format!("eq.{NBSP}1"), "#eq:energy".to_owned()),
        ]
    );
}

#[test]
fn sections_get_hierarchical_numbers() {
    let text = "# Intro {#sec:intro}\n\n## Scope {#sec:scope}\n\n## Terms\n\n# Method {#sec:method}\n\n### Deep {#sec:deep}\n\nSee @sec:scope, @Sec:method and @sec:deep.\n";
    let numbered = CrossrefOptions {
        number_sections: true,
        ..CrossrefOptions::default()
    };
    let (doc, _, stats) = resolve(text, numbered);
    assert_eq!(stats.sections, 4);
    let texts: Vec<String> = links(&doc).into_iter().map(|(text, _)| text).collect();
    assert_eq!(
        texts,
        [
            format!("sec.{NBSP}1.1"),
            format!("Section{NBSP}2"),
            format!("sec.{NBSP}2.0.1"),
        ]
    );
    let (doc, _, _) = resolve(text, CrossrefOptions::default());
    let texts: Vec<String> = links(&doc).into_iter().map(|(text, _)| text).collect();
    assert_eq!(texts, ["Scope", "Method", "Deep"]);
}

#[test]
fn chapters_restart_the_numbers() {
    let text = "# One\n\n![A](a.png){#fig:a}\n\n# Two\n\n![B](b.png){#fig:b}\n\n@fig:b\n";
    let (doc, _, _) = resolve(
        text,
        CrossrefOptions {
            chapters: true,
            ..CrossrefOptions::default()
        },
    );
    assert_eq!(links(&doc)[0].0, format!("fig.{NBSP}2.1"));
}

#[test]
fn bibliographic_citations_stay_unchanged() {
    let (doc, context, stats) = resolve(
        "![A](a.png){#fig:a}\n\nAs @smith2020 shows [@doe2021; @fig:a].\n",
        CrossrefOptions::default(),
    );
    assert_eq!(stats.resolved, 1);
    assert_eq!(cites(&doc), ["smith2020", "doe2021"]);
    assert_eq!(links(&doc), [(format!("fig.{NBSP}1"), "#fig:a".to_owned())]);
    assert!(context.diagnostics().is_empty());
}

#[test]
fn an_unresolved_reference_warns_and_stays_a_citation() {
    let (doc, context, stats) = resolve(
        "See @fig:nosuch and @tbl:gone.\n",
        CrossrefOptions::default(),
    );
    assert_eq!(stats.unresolved, 2);
    assert_eq!(cites(&doc), ["fig:nosuch", "tbl:gone"]);
    let codes: Vec<&str> = context
        .diagnostics()
        .iter()
        .map(|d| d.code.as_str())
        .collect();
    assert_eq!(codes, ["W_CROSSREF_UNRESOLVED", "W_CROSSREF_UNRESOLVED"]);
    assert!(context.diagnostics()[0].message.contains("@fig:nosuch"));
}

#[test]
fn metadata_changes_the_words() {
    let text = "---\nfigureTitle: Abbildung\nfigPrefix: Abb.\neqnIndexTemplate: \"[$$i$$]\"\n---\n\n![A](a.png){#fig:a}\n\n$$x$$ {#eq:x}\n\n@fig:a @Fig:a\n";
    let (doc, _, _) = resolve(text, CrossrefOptions::default());
    let texts: Vec<String> = links(&doc).into_iter().map(|(text, _)| text).collect();
    assert_eq!(texts, [format!("Abb.{NBSP}1"), format!("Abbildung{NBSP}1")]);
    let mut maths = Vec::new();
    query_inlines(&doc.blocks, |inline| {
        if let Inline::Math(_, tex) = inline {
            maths.push(tex.clone());
        }
    });
    assert_eq!(maths, ["x\\qquad[1]"]);
}

#[test]
fn a_wrong_kind_does_not_resolve() {
    let (_, context, stats) = resolve(
        "![A](a.png){#fig:a}\n\n@tbl:a\n",
        CrossrefOptions::default(),
    );
    assert_eq!(stats.unresolved, 1);
    assert_eq!(context.diagnostics().len(), 1);
}

/// Returns the text of each citation in document order.
fn cite_texts(doc: &Pandoc) -> Vec<String> {
    let mut out = Vec::new();
    query_inlines(doc, |inline| {
        if let Inline::Cite(b) = inline {
            let (_, content) = &**b;
            out.push(stringify(content));
        }
    });
    out
}

#[test]
fn kept_citations_keep_their_prefix_suffix_and_locator() {
    let (doc, _, _) = resolve(
        "![A](a.png){#fig:a}\n\nSee [see @doe2021, p. 4; @fig:a] and [-@roe2020, ch. 2].\n",
        CrossrefOptions::default(),
    );
    assert_eq!(
        cite_texts(&doc),
        [
            format!("[see @doe2021, p.{NBSP}4]"),
            "[-@roe2020, ch. 2]".to_owned()
        ]
    );
}

#[test]
fn references_inside_link_text_stay_citations() {
    let (doc, _, stats) = resolve(
        "![A](a.png){#fig:a}\n\n[About @fig:a](https://x.test/)\n",
        CrossrefOptions::default(),
    );
    assert_eq!(stats.resolved, 0);
    assert_eq!(links(&doc).len(), 1);
    assert_eq!(cites(&doc), ["fig:a"]);
}

#[test]
fn chapters_come_from_the_metadata() {
    let (doc, _) = read("---\nchapters: true\n---\n\n# One\n\ntext\n");
    assert!(chapters_from_meta(&doc.meta));
    let (doc, _) = read("---\nchapters: false\n---\n\ntext\n");
    assert!(!chapters_from_meta(&doc.meta));
    assert!(!chapters_from_meta(&Meta::default()));
}

#[test]
fn duplicate_labels_keep_distinct_numbers_across_persistent_cache_runs() {
    let dir =
        std::env::temp_dir().join(format!("weavon-crossref-dup-cache-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let cache = crate::cache::PersistentCache::open(&dir).unwrap();
    let src = "![First](a.png){#fig:dup}\n\n![Second](b.png){#fig:dup}\n\nSee @fig:dup.\n";

    let (mut cold, mut ctx_cold) = read(src);
    resolve_crossrefs_with_cache(
        &mut cold,
        &CrossrefOptions::default(),
        Some(&cache),
        None,
        &[],
        &mut ctx_cold,
    )
    .unwrap();

    let (mut warm, mut ctx_warm) = read(src);
    resolve_crossrefs_with_cache(
        &mut warm,
        &CrossrefOptions::default(),
        Some(&cache),
        None,
        &[],
        &mut ctx_warm,
    )
    .unwrap();

    let cold_text = format!("{cold:?}");
    let warm_text = format!("{warm:?}");
    assert!(cold_text.contains(r#"Figure\u{a0}1:"#), "{cold_text}");
    assert!(cold_text.contains(r#"Figure\u{a0}2:"#), "{cold_text}");
    assert_eq!(warm, cold);
    assert_eq!(warm_text, cold_text);
    let _ = std::fs::remove_dir_all(&dir);
}
