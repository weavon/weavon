use weavon_ast::slicing::CellExt as _;

mod blocks;
mod inlines;
mod marks;
mod ordered;
mod tables;

use crate::CrateResult as Result;
use weavon_ast::source::NodeRef;
use weavon_ast::{Inline, MetaValue, Pandoc, Text};
use weavon_core::{Context, LogMessage, WrapOption, WriterOptions};
use weavon_layout::{Stream, literal};
use weavon_templates::{Context as TemplateContext, Val};

use crate::limit;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Dialect {
    Modern,
    Asciidoctor,
    Legacy,
}

pub(super) fn write(
    doc: &Pandoc,
    options: &WriterOptions,
    context: &mut Context,
    dialect: Dialect,
) -> Result<Text> {
    let math = inspect(doc, context.limits.max_nesting_depth)?;
    let max = usize::try_from(context.limits.max_output_size).unwrap_or(usize::MAX);
    let new_renderer = || Renderer {
        options,
        dialect,
        context: &*context,
        messages: Vec::new(),
        ids: Default::default(),
        in_list: false,
    };
    let mut renderer = new_renderer();
    let mut stream = Stream::limited(renderer.width(), max).with_stop(context.layout_stop());
    renderer.blocks_into(&doc.blocks, blocks::ListDepth::default(), 0, &mut stream);
    let body = stream.finish_limited();
    context.check_deadline()?;
    let mut body = body.ok_or_else(|| limit("output size"))?;
    if let Some(template) = &options.template {
        let meta_renderer = std::cell::RefCell::new(new_renderer());
        let mut variables = TemplateContext::from_meta(
            &doc.meta,
            &mut |blocks| {
                meta_renderer
                    .write_ref()
                    .blocks(blocks, blocks::ListDepth::default(), 0)
            },
            &mut |inlines| meta_renderer.read_ref().inlines(inlines, false, false),
        );
        renderer
            .messages
            .extend(meta_renderer.into_inner().messages);
        variables.0.extend(options.variables.0.clone());
        let titled = ["title", "author", "date"]
            .iter()
            .any(|key| variables.get(key).is_some());
        for (key, value) in [
            ("titleblock", titled),
            ("toc", options.table_of_contents),
            ("math", math && dialect != Dialect::Legacy),
        ] {
            if value {
                variables.insert(key, Val::Bool(true));
            }
        }
        variables.insert("body", literal(body));
        body = context.render_template(template, &variables, None)?;
    } else {
        if !body.is_empty() && !body.ends_with('\n') {
            body.push('\n');
        }
        if body.len() > max {
            return Err(crate::BoxError::from(limit("output size")));
        }
    }
    for message in renderer.messages {
        context.report(message);
    }
    Ok(body.into())
}

struct Renderer<'a> {
    options: &'a WriterOptions,
    dialect: Dialect,
    context: &'a Context,
    messages: Vec<LogMessage>,
    ids: weavon_core::shared::IdentifierSet,
    in_list: bool,
}

impl Renderer<'_> {
    fn width(&self) -> Option<usize> {
        (self.options.wrap_text == WrapOption::WrapAuto && self.options.columns > 0)
            .then_some(self.options.columns as usize)
    }
}

/// Checks the depth of each node and tells whether the document has a formula.
fn inspect(doc: &Pandoc, limit_depth: usize) -> Result<bool> {
    let mut metas: Vec<_> = doc.meta.0.values().map(|value| (0, value)).collect();
    let mut nodes: Vec<_> = doc.blocks.iter().map(|b| (0, NodeRef::Block(b))).collect();
    let too_deep = || Err(crate::BoxError::from(limit("nesting depth")));
    while let Some((depth, meta)) = metas.pop() {
        if depth > limit_depth {
            return too_deep();
        }
        let next = depth + 1;
        match meta {
            MetaValue::MetaBlocks(blocks) => {
                nodes.extend(blocks.iter().map(|block| (next, NodeRef::Block(block))));
            }
            MetaValue::MetaInlines(inlines) => {
                nodes.extend(inlines.iter().map(|inline| (next, NodeRef::Inline(inline))));
            }
            MetaValue::MetaMap(map) => metas.extend(map.values().map(|value| (next, value))),
            MetaValue::MetaList(list) => metas.extend(list.iter().map(|value| (next, value))),
            _ => {}
        }
    }
    let mut math = false;
    while let Some((depth, node)) = nodes.pop() {
        if depth > limit_depth {
            return too_deep();
        }
        math |= matches!(node, NodeRef::Inline(Inline::Math(..)));
        let next = depth + usize::from(matches!(node, NodeRef::Block(_) | NodeRef::Inline(_)));
        nodes.extend(node.children().into_iter().map(|child| (next, child)));
    }
    Ok(math)
}
