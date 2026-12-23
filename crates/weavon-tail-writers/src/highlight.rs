use std::borrow::Cow;

use crate::CrateResult as Result;
use weavon_ast::Attr;
use weavon_core::{Error, HighlightMethod, WriterOptions};
use weavon_highlight::{HighlightedCode, Registry, Style};

pub(super) fn registry(options: &WriterOptions) -> Result<Cow<'static, Registry>> {
    let mut registry = Cow::Borrowed(Registry::embedded());
    if !options.syntax_definitions.is_empty() {
        for file in &options.syntax_definitions {
            let text = std::str::from_utf8(&file.bytes).map_err(|error| {
                Error::App(weavon_highlight::utf8_message(&file.bytes, &error).into())
            })?;
            registry
                .to_mut()
                .add_definition(&file.path, text)
                .map_err(|e| Error::App(e.into()))?;
        }
    }
    Ok(registry)
}

pub(super) fn code(
    registry: &Registry,
    attr: &Attr,
    code: &str,
    options: &WriterOptions,
    depth: usize,
) -> Option<std::result::Result<HighlightedCode, String>> {
    if options.highlight_method == HighlightMethod::None || attr.classes.is_empty() {
        return None;
    }
    registry.highlight_classes(&attr.classes, code, depth)
}

pub(super) fn theme(options: &WriterOptions) -> Result<Style> {
    if let Some(file) = &options.highlight_theme {
        let text = std::str::from_utf8(&file.bytes).map_err(|error| {
            Error::App(weavon_highlight::utf8_message(&file.bytes, &error).into())
        })?;
        (Style::from_json(text).map_err(|e| Error::App(e.into()))).map_err(Into::into)
    } else {
        let name = options.highlight_style.as_deref().unwrap_or("pygments");
        (Style::builtin(name)
            .ok_or_else(|| crate::app_err_fmt(format_args!("Unknown highlight style {name}."))))
        .map_err(Into::into)
    }
}
