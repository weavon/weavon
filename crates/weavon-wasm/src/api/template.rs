//! The template of a standalone output.

use std::borrow::Cow;

use weavon::formats;
use weavon::templates::{CompileError, Template};
use weavon_core::templates::Val;
use weavon_core::{Context, Error, FormatId, WriterOptions};

use super::Failure;

/// The template text of a request.
pub(super) struct Custom<'a> {
    /// The name in the messages. `None` gives `template.WRITER`.
    pub(super) name: Option<&'a str>,
    pub(super) text: &'a str,
}

/// Sets the options of a standalone output with the format `writer`.
///
/// Pandoc ignores the template text of a format that has no default template.
/// The writer of such a format takes the presence of a template as the
/// standalone flag, so it gets an empty template.
pub(super) fn set_standalone(
    options: &mut WriterOptions,
    writer: &str,
    custom: Option<&Custom<'_>>,
    context: &mut Context,
) -> Result<(), Failure> {
    let mode = context.compat_mode();
    if !formats::writer_with_mode(writer, mode).is_some_and(|writer| writer.renders_template()) {
        options.template = Some(Template::default());
        return Ok(());
    }
    options.template = Some(match custom {
        Some(custom) => custom_template(custom, writer, context)?,
        None => default_template(writer, context)?,
    });
    if options.variables.get("pandoc-version").is_none() {
        options
            .variables
            .insert("pandoc-version", Val::text(weavon::PANDOC_VERSION));
    }
    Ok(())
}

/// Compiles the template of a request.
///
/// A partial comes from the files of the request or from the `read_file`
/// callback, and then from the embedded data.
fn custom_template(
    custom: &Custom<'_>,
    writer: &str,
    context: &mut Context,
) -> Result<Template, Failure> {
    let clean = |text: &str| text.trim_start_matches('\u{feff}').replace('\r', "");
    let default_name = format!("template.{writer}");
    let name = custom.name.unwrap_or(&default_name);
    let max_depth = context.limits.max_nesting_depth;
    let mut load = |path: &str| -> Result<String, Error> {
        if context.host().file_exists(path) {
            let bytes = context
                .host()
                .read_file(path)
                .map_err(|error| Error::App(format!("{path}: {error}").into()))?;
            return String::from_utf8(bytes)
                .map(|text| clean(&text))
                .map_err(|_| Error::App(format!("{path}: the partial is not valid UTF-8").into()));
        }
        embedded_partial(path)
    };
    compile(name, &clean(custom.text), max_depth, &mut load)
}

fn embedded_partial(path: &str) -> Result<String, Error> {
    let name = path.rsplit('/').next().unwrap_or(path);
    weavon_data::data_file(&format!("templates/{name}"))
        .and_then(|bytes| std::str::from_utf8(bytes).ok())
        .map(str::to_owned)
        .ok_or_else(|| Error::CouldNotFindDataFile(path.into()))
}

fn compile(
    name: &str,
    source: &str,
    max_depth: usize,
    load: &mut dyn FnMut(&str) -> Result<String, Error>,
) -> Result<Template, Failure> {
    Template::compile(name, source, max_depth, load).map_err(|error| match error {
        CompileError::Partial(error) => Failure::from(error),
        other => Failure::Convert(format!("the template '{other}' is not valid.")),
    })
}

/// Compiles the default template of a writer from the embedded data. A format
/// that has no default template, for example `json`, gives an empty template.
fn default_template(writer: &str, context: &Context) -> Result<Template, Failure> {
    let format = FormatId::from_name(writer);
    let data_name = match format {
        Some(
            FormatId::LlmMarkdown
            | FormatId::DocusaurusMdx
            | FormatId::MkdocsMd
            | FormatId::HugoMd
            | FormatId::StarlightMd
            | FormatId::MystMd,
        ) => "commonmark",
        _ => writer,
    };
    let Some(source) = weavon_data::default_template(data_name) else {
        return Ok(Template::default());
    };
    let source = if context.compat_mode().is_native() {
        native_source(format, source)
    } else {
        Cow::Borrowed(source)
    };
    let name = format!("templates/default.{writer}");
    let max_depth = context.limits.max_nesting_depth;
    compile(&name, &source, max_depth, &mut embedded_partial)
}

/// Makes the same changes to a default template as the program in native mode.
/// HTML names Weavon as its generator, and LaTeX shows an abstract also
/// without a title.
fn native_source(format: Option<FormatId>, source: &str) -> Cow<'_, str> {
    match format {
        Some(FormatId::Html | FormatId::Html5 | FormatId::Html4) => Cow::Owned(source.replacen(
            "content=\"pandoc $pandoc-version$\"",
            &format!("content=\"weavon {}\"", weavon::WEAVON_VERSION),
            1,
        )),
        Some(FormatId::Latex) => Cow::Owned(source.replacen(
            "\\maketitle\n$if(abstract)$\n\\begin{abstract}\n$abstract$\n\\end{abstract}\n$endif$\n$endif$",
            "\\maketitle\n$endif$\n$if(abstract)$\n\\begin{abstract}\n$abstract$\n\\end{abstract}\n$endif$",
            1,
        )),
        _ => Cow::Borrowed(source),
    }
}
