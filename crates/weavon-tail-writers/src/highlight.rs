use std::borrow::Cow;

use crate::CrateResult as Result;
use weavon_ast::Attr;
use weavon_core::{Error, HighlightMethod, WriterOptions};
use weavon_highlight::{HighlightedCode, Registry, Style};

/// Loads the syntax definitions. When one is wrong, `report` gets the error
/// and the result has only the definitions of the program.
pub(super) fn registry(
    options: &WriterOptions,
    report: &mut dyn FnMut(crate::BoxError),
) -> Cow<'static, Registry> {
    let embedded = Cow::Borrowed(Registry::embedded());
    if options.syntax_definitions.is_empty() {
        return embedded;
    }
    let mut registry = Registry::embedded().clone();
    let files = options.syntax_definitions.iter();
    match registry.add_definitions(files.map(|file| (file.path.as_str(), &*file.bytes))) {
        Ok(()) => Cow::Owned(registry),
        Err(error) => {
            report(Error::App(error.into()).into());
            embedded
        }
    }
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

pub(super) fn theme(options: &WriterOptions) -> Result<Box<Style>> {
    if let Some(file) = &options.highlight_theme {
        let text = std::str::from_utf8(&file.bytes).map_err(|error| {
            Error::App(weavon_highlight::utf8_message(&file.bytes, &error).into())
        })?;
        match Style::from_json(text) {
            Ok(style) => Ok(Box::new(style)),
            Err(error) => Err(Error::App(error.into()).into()),
        }
    } else {
        let name = options.highlight_style.as_deref().unwrap_or("pygments");
        match Style::builtin(name) {
            Some(style) => Ok(Box::new(style)),
            None => Err(crate::app_err_fmt(format_args!("Unknown highlight style {name}.")).into()),
        }
    }
}
