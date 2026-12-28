mod eval;
mod lower;
mod math;
mod parser;
mod spans;
mod symbols;

use crate::CrateResult as Result;
use weavon_ast::slicing::SliceExt as _;
use weavon_ast::*;
use weavon_core::shared::{
    CommonmarkIdentifierSet, IdentifierSet, auto_identifier, commonmark_auto_identifier,
};
use weavon_core::{Context, Error, Extension, ReaderOptions, Sources};

pub(super) fn read(
    sources: &Sources,
    options: &ReaderOptions,
    context: &mut Context,
) -> Result<Pandoc> {
    let limit = context.limits.max_input_size;
    let size = sources
        .0
        .iter()
        .try_fold(0usize, |sum, source| sum.checked_add(source.text.len()));
    if size.is_none_or(|n| n as u64 > limit) {
        return Err(crate::BoxError::from(parser::error(
            "",
            0,
            "The Typst input exceeds the size limit.",
        )));
    }
    let depth = context.limits.max_nesting_depth;
    let text: std::borrow::Cow<'_, str> = if let [source] = sources.0.as_slice() {
        std::borrow::Cow::Borrowed(source.text.as_str())
    } else {
        std::borrow::Cow::Owned(sources.concat().into_string())
    };
    let name = sources.0.first().map_or("", |source| source.name.as_str());
    let (marks, weight) = parser::parse(&text, name, depth)?;
    let files = eval::File::default();
    let mut doc = eval::evaluate(
        &text,
        name,
        (&marks, weight),
        &files,
        depth,
        options,
        context,
    )?;
    let recorder = context
        .span_recorder()
        .map(|recorder| spans::record(&text, &marks, recorder));
    let mut labels: Vec<weavon_ast::Text> = Vec::new();
    weavon_ast::walk::query_blocks(&doc, |block| {
        let id = match block {
            Block::Header(b) => &b.1.id,
            Block::Figure(b) => &b.0.id,
            Block::Div(b) => &b.0.id,
            _ => return,
        };
        if !id.is_empty() {
            labels.push(id.clone());
        }
    });
    let mut has_references = false;
    weavon_ast::walk::query_inlines(&doc, |inline| match inline {
        Inline::Span(b) if !b.0.id.is_empty() => labels.push(b.0.id.clone()),
        Inline::Link(_) | Inline::Cite(_) => {
            has_references |= is_reference(inline) || matches!(inline, Inline::Cite(_));
        }
        _ => {}
    });
    labels.sort_cold();
    labels.dedup();
    if has_references {
        weavon_ast::walk::walk_mut(&mut doc, &mut References(&labels));
    }
    if options.extensions.contains(Extension::AutoIdentifiers) {
        let mut pandoc = IdentifierSet::new();
        let mut gfm =
            CommonmarkIdentifierSet::with_explicit(labels.iter().map(weavon_ast::Text::as_str));
        weavon_ast::walk::walk_blocks_mut(&mut doc, |block| {
            if let Block::Header(b) = block {
                let (_, attr, xs) = &mut **b;
                if attr.id.is_empty() {
                    attr.id = if options.extensions.contains(Extension::GfmAutoIdentifiers) {
                        gfm.unique(&commonmark_auto_identifier(xs, options.extensions))
                    } else {
                        pandoc.unique(&auto_identifier(xs, options.extensions))
                    };
                } else {
                    pandoc.register(&attr.id);
                }
            }
        });
    }
    context.store_spans(recorder, &doc.blocks);
    Ok(doc)
}

fn is_reference(inline: &Inline) -> bool {
    matches!(inline, Inline::Link(b) if b.0.has_class("typst-ref"))
}

struct References<'a>(&'a [weavon_ast::Text]);

impl weavon_ast::walk::VisitorMut for References<'_> {
    fn inline(&mut self, inline: &mut Inline) {
        if is_reference(inline)
            && let Inline::Link(b) = inline
        {
            let (attr, _, target) = &mut **b;
            let id = target.url.trim_start_matches('#');
            if self.0.binary_search_by(|k| k.as_str().cmp(id)).is_ok() {
                *attr.classes.at_mut(0) = weavon_core::shared::text_from("ref");
            } else {
                *inline = lower::citation(id, CitationMode::NormalCitation, vec![]);
            }
        }
    }

    fn inlines(&mut self, inlines: &mut Vec<Inline>) {
        let cites = inlines.iter().filter(|x| matches!(x, Inline::Cite(_)));
        if cites.count() < 2 {
            return;
        }
        let mut merged = Vec::with_capacity(inlines.len());
        let mut adjacent = false;
        let mut whitespace = Vec::new();
        for inline in std::mem::take(inlines) {
            match inline {
                Inline::Cite(b) if adjacent => {
                    let (mut citations, mut fallback) = *b;
                    if let Some(Inline::Cite(b)) = merged.last_mut() {
                        let (prior, text) = &mut **b;
                        prior.append(&mut citations);
                        text.append(&mut fallback);
                    }
                    whitespace.clear();
                }
                Inline::Space | Inline::SoftBreak if adjacent => whitespace.push(inline),
                inline => {
                    merged.append(&mut whitespace);
                    adjacent = matches!(inline, Inline::Cite(..));
                    merged.push(inline);
                }
            }
        }
        merged.append(&mut whitespace);
        *inlines = merged;
    }
}

fn limit_error(pos: usize, source: &str) -> Error {
    parser::error(source, pos, "The Typst evaluation limit was exceeded.")
}
