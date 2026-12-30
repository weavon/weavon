use super::*;
use weavon::AccessibleMath;

pub(super) fn math(
    doc: &mut Pandoc,
    context: &Context,
    html: bool,
    embedded_pdf: bool,
) -> Result<()> {
    if html {
        let mut failure = None;
        weavon::ast::walk::walk_inlines_mut(doc, |node| {
            if let weavon::ast::Inline::Math(kind, tex) = node
                && failure.is_none()
            {
                let display = *kind == weavon::ast::MathType::DisplayMath;
                match weavon_accessible_math::describe(tex, display, context.office_math(tex)) {
                    Ok((formula, alt)) => {
                        *node = weavon::ast::Inline::raw_inline(
                            weavon::ast::Format("html".into()),
                            alt.label(&formula).into(),
                        )
                    }
                    Err(error) => failure = Some(error),
                }
            }
        });
        if let Some(error) = failure {
            return Err(app_err!("Cannot describe this equation. {}", error));
        }
    } else if !embedded_pdf {
        return Err(app_err!(
            "Use HTML or the embedded PDF engine with --accessible."
        ));
    }
    Ok(())
}

fn inspect_destination(
    policy: weavon::destination::Destination,
    name: &str,
    converted: &Converted,
) -> Result<i32> {
    let bytes = match converted {
        Converted::Targets { outputs, .. } => {
            let mut status = 0;
            for (name, output) in outputs {
                status = status.max(inspect_destination(policy, name, output)?);
            }
            return Ok(status);
        }
        Converted::Bytes(bytes) | Converted::Ansi(bytes) | Converted::ChunkedHtml(bytes) => bytes,
        Converted::Streamed => return Err(app_err!("Destination checks need buffered output.")),
    };
    let report = policy.check(name, bytes).map_err(|e| app_err!("{}", e))?;
    crate::stderr::text(&format!("{}\n", report.json)).map_err(|e| app_err!("{}",display: e))?;
    Ok(report.status)
}

pub(super) fn checked(
    settings: &Settings,
    converted: &Converted,
    predicate: Option<&mut i32>,
) -> Result<bool> {
    if let Some(policy) = settings.native.destination {
        let status = inspect_destination(
            policy,
            settings.output_file.as_deref().unwrap_or("-"),
            converted,
        )?;
        if status != 0 {
            if let Some(code) = predicate {
                *code = status;
                return Ok(false);
            }
            return Err(app_err!("The output did not pass its destination checks."));
        }
    }
    Ok(true)
}

pub(super) fn stream_json(settings: &Settings, capture: bool, deps: bool) -> bool {
    settings.native.destination.is_none()
        && !settings.native.json.enabled()
        && !capture
        && settings.native.outputs.is_empty()
        && !deps
        && !settings.native.envelope
        && !(settings.native.mode.is_native()
            && settings
                .output_file
                .as_deref()
                .is_none_or(|path| path == "-")
            && std::io::stdout().is_terminal())
}

/// Runs the one native conversion of a `weavon` process under its memory
/// limit, with its drawing on a terminal, and returns the exit code.
pub(crate) fn run_native(settings: Box<Settings>, positional: Vec<String>) -> Result<i32> {
    let inputs = input_files(&settings, positional.clone());
    let progress = crate::terminal::convert_progress(&settings, &inputs);
    let result =
        match crate::memory::limit_conversion(settings.native.max_memory, settings.native.json)? {
            Some(code) => Ok(code),
            None if crate::subcommands::check::preflight::wants_png(&settings) => {
                crate::subcommands::check::preflight::png(*settings, positional)
            }
            None if settings.native.destination.is_some() => {
                let mut status = 0;
                run_with(
                    *settings,
                    positional,
                    RunHooks {
                        predicate: Some(&mut status),
                        process_exits: true,
                        ..RunHooks::default()
                    },
                )?;
                Ok(status)
            }
            None => run_once(*settings, positional).map(|()| 0),
        };
    if let Some(progress) = progress {
        progress.finish(matches!(result, Ok(0)));
    }
    result
}
pub(super) fn check_pdf(converted: &Converted) -> Result<()> {
    if let Converted::Bytes(bytes) = converted {
        let report =
            weavon_pdf::check_pdf_compliance(bytes, weavon_pdf::ComplianceStandard::PdfUa1);
        if !report.passed {
            return Err(app_err!(
                "The PDF accessibility check failed. {}",
                report.format_json()
            ));
        }
    }
    Ok(())
}

pub(super) fn is_epub(format: &str) -> bool {
    matches!(
        FormatId::from_name(format),
        Some(FormatId::Epub | FormatId::Epub2 | FormatId::Epub3)
    )
}

pub(super) fn check_epub_cover(
    doc: &Pandoc,
    options: &WriterOptions,
    context: &mut Context,
) -> Result<()> {
    let variable = match options.variables.get("epub-cover-image") {
        Some(weavon_templates::Val::Simple(text)) => Some(text.render(None)),
        _ => None,
    };
    let metadata = || {
        let value = doc.meta.get("cover-image")?;
        Some(weavon::shared::stringify_meta(value).into_string())
    };
    if let Some(path) = variable.or_else(|| metadata().filter(|path| !path.is_empty())) {
        context
            .host()
            .read_file(&path)
            .map_err(|error| io_error(&path, "openBinaryFile", &error))?;
    }
    Ok(())
}
