//! Tests of the source spans of `Context::track_source_spans`.

use weavon_ast::source::{NodePath, SourceMap, resolve};
use weavon_core::{Context, ReaderOptions, Sources, default_extensions};

fn read(text: &str, track: bool) -> (weavon_ast::Pandoc, SourceMap) {
    let mut options = ReaderOptions::default();
    options.extensions = default_extensions("latex");
    let mut context = Context::pure();
    context.set_track_source_spans(track);
    let doc = crate::read(&Sources::from_text(text), &options, &mut context)
        .unwrap_or_else(|e| unreachable!("{e}"));
    (doc, context.span_table().clone())
}

fn dump(text: &str) -> Vec<String> {
    let (doc, map) = read(text, true);
    assert!(
        map.invalid_spans(text).is_empty(),
        "{:?}",
        map.invalid_spans(text)
    );
    map.iter()
        .map(|(path, entry)| {
            let node = resolve(&doc.blocks, path).map(|n| n.kind());
            assert_eq!(node, Some(entry.kind), "{path}");
            format!(
                "{path} {:?} {:?}",
                entry.kind,
                entry.span.slice(text).unwrap_or("?")
            )
        })
        .collect()
}

fn span_text<'t>(map: &SourceMap, text: &'t str, path: &[u32]) -> Option<&'t str> {
    map.get(&NodePath::from_indices(path.iter().copied()))?
        .slice(text)
}

const SAMPLE: &str = "\\newcommand{\\foo}{bar}\n\\section{Intro \\emph{é}}\\label{sec:intro}\n\nSome \\texttt{code} and \\href{http://x}{a link} with $x^2$ and \\foo.\n\n\\begin{itemize}\n\\item one\n\\item two \\textbf{b}\n\\end{itemize}\n\n\\begin{quote}\nquoted\n\\end{quote}\n\n\\begin{verbatim}\nfn x() {}\n\\end{verbatim}\n";

#[test]
fn spans_do_not_change_the_document() {
    let (plain, map) = read(SAMPLE, false);
    assert!(map.is_empty());
    let (tracked, map) = read(SAMPLE, true);
    assert!(!map.is_empty());
    assert_eq!(plain, tracked);
    assert_eq!(
        weavon_ast::json::to_json(&plain),
        weavon_ast::json::to_json(&tracked)
    );
}

#[test]
fn commands_and_environments_have_exact_spans() {
    let entries = dump(SAMPLE);
    let (_, map) = read(SAMPLE, true);
    let at = |path: &[u32]| span_text(&map, SAMPLE, path);
    assert_eq!(
        at(&[0]),
        Some("\\section{Intro \\emph{é}}\\label{sec:intro}"),
        "{entries:#?}"
    );
    assert_eq!(at(&[0, 2]), Some("\\emph{é}"), "{entries:#?}");
    assert_eq!(
        at(&[1]),
        Some("Some \\texttt{code} and \\href{http://x}{a link} with $x^2$ and \\foo."),
        "{entries:#?}"
    );
    assert_eq!(at(&[1, 2]), Some("\\texttt{code}"), "{entries:#?}");
    assert_eq!(
        at(&[1, 6]),
        Some("\\href{http://x}{a link}"),
        "{entries:#?}"
    );
    assert_eq!(at(&[1, 10]), Some("$x^2$"), "{entries:#?}");
    assert_eq!(
        at(&[2]),
        Some("\\begin{itemize}\n\\item one\n\\item two \\textbf{b}\n\\end{itemize}"),
        "{entries:#?}"
    );
    assert_eq!(
        at(&[3]),
        Some("\\begin{quote}\nquoted\n\\end{quote}"),
        "{entries:#?}"
    );
    assert_eq!(
        at(&[4]),
        Some("\\begin{verbatim}\nfn x() {}\n\\end{verbatim}"),
        "{entries:#?}"
    );
}

#[test]
fn the_blocks_of_a_document_environment_keep_their_spans() {
    let text = "\\documentclass{article}\n\\begin{document}\n\\section{One}\nText.\n\\section{Two}\n\\end{document}\n";
    let entries = dump(text);
    assert!(
        entries.contains(&r#"/0 Header "\\section{One}""#.to_owned()),
        "{entries:?}"
    );
    assert!(
        entries.contains(&r#"/2 Header "\\section{Two}""#.to_owned()),
        "{entries:?}"
    );
    assert!(
        entries.contains(&r#"/1 Para "Text.""#.to_owned()),
        "{entries:?}"
    );
}

#[test]
fn fast_run_dashes_at_end_of_cell_keep_full_source_span() {
    for text in [
        "\\begin{tabular}{l}\\a--\\end{tabular}",
        "\\begin{tabular}{l}\\a---\\end{tabular}",
    ] {
        let expected_cell = &text["\\begin{tabular}{l}".len()..text.len() - "\\end{tabular}".len()];
        let (_, map) = read(text, true);
        assert!(
            map.invalid_spans(text).is_empty(),
            "{:?}",
            map.invalid_spans(text)
        );
        let cell_spans: Vec<_> = map
            .iter()
            .filter_map(|(_, entry)| entry.span.slice(text))
            .collect();
        assert!(
            cell_spans.contains(&expected_cell),
            "expected span {expected_cell:?} in {cell_spans:?} for {text:?}"
        );
    }
}
