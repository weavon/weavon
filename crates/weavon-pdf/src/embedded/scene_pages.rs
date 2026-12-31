use std::sync::Arc;

use weavon_ast::Pandoc;
use weavon_core::Context;
use weavon_scene::{SceneContext as _, SceneDoc};
use weavon_typeset::{has_scene_sections, unchanged_scene};

use super::EmbeddedPdfOptions;

const PAGE_FIELDS: [&str; 5] = ["papersize", "geometry", "margin", "fontsize", "columns"];

#[inline(never)]
pub(super) fn source_pages(
    context: &Context,
    doc: &Pandoc,
    options: &EmbeddedPdfOptions,
    css: &str,
    lookup: &dyn Fn(&str) -> Vec<String>,
) -> Option<Arc<SceneDoc>> {
    let scene = context.scene()?;
    let flow = !context.compat_mode().is_native()
        || !css.trim().is_empty()
        || options.preset.is_some()
        || options.columns > 1
        || options.table_of_contents
        || options.list_of_figures
        || options.list_of_tables
        || options.number_sections
        || [
            &options.header_left,
            &options.header_right,
            &options.footer_left,
            &options.footer_right,
        ]
        .into_iter()
        .any(Option::is_some)
        || PAGE_FIELDS.iter().any(|name| !lookup(name).is_empty());
    let shown = !flow
        && has_scene_sections(scene)
        && unchanged_scene(scene, doc, context.conversion_limits().max_xml_memory);
    if shown { context.scene_arc() } else { None }
}
