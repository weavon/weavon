//! Redacts a document and writes a report with counts.

#![forbid(unsafe_code)]

use crate::Result;
use crate::lists::CollectVec as _;
use weavon::shared::IntoText;
mod docx;
mod markup;
mod verify;

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::path::Path;
use weavon::ast::SortCold as _;

use weavon::ast::json::JsonWriter;
use weavon::ast::{Block, Inline, MetaValue, Pandoc, walk};
use weavon::cache::BatchCache;
use weavon::redact::{
    RedactOptions, RedactProfile, RedactReport, RedactionLeak, RedactionVerifier,
    image_metadata_leaks, redact_with_unmatched, scrub_image_metadata,
};
use weavon::{
    CapabilityPolicy, CompatMode, ConfiguredNativeHost, Context, Error, Extension, FormatId,
    FormatSpec, MediaItem, NetworkPolicy, ReaderOptions, ScopedNativeHost, Writer, WriterOptions,
    formats,
};
use weavon_archive::media::{
    base64_encode, decode_data_uri, decode_data_uri_as_browser, decode_percent_bytes,
    image_size_and_mime, mime_from_extension,
};
use weavon_archive::xml::{self, XmlElement, XmlLimits, XmlNode, XmlOptions};
use weavon_archive::zip::{Archive, ArchiveLimits, ArchiveWriter};

use super::args::{Arg, Args};
use super::document::{
    LoadOptions, check_output_file, load_bytes, note, note_diagnostics, note_diagnostics_from,
    read_bytes, refuse_output_over_input, write_regular_output,
};
use super::docx_parts::{decode_xml_bytes, is_wml_element};
pub use docx::deep_scrub_docx;
use docx::{
    DC_NS, OmittedKind, OmittedParts, WML_FORBIDDEN_COMMENTS, WML_FORBIDDEN_REVISIONS,
    harvest_input_sensitive_artifacts, has_jpeg_png_or_gif_signature, is_app_metadata,
    is_core_metadata, is_ns_element, open_package, part_names, read_part,
};
pub use verify::{VerificationReport, verify_redacted_output};

#[inline(never)]
pub(super) fn private_error(error: crate::BoxError, machine: bool) -> crate::BoxError {
    if !machine {
        return error;
    }
    if error.native_code() == "E_NO_MATCH" {
        return weavon::error::no_match().into();
    }
    if matches!(*error, Error::Option(_)) {
        return opt_err!("Give redaction terms or a profile and a new output file.");
    }
    app_err!("Redaction failed. Check the input and use a new output file.")
}

pub(super) fn job_id() -> Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| app_err!("Cannot generate a job ID."))?;
    Ok(format!("job_{:032x}", u128::from_le_bytes(bytes)))
}

#[inline(never)]
pub(super) fn receipt(id: &str, status: &str) -> Result<i32> {
    let mut w = JsonWriter::new();
    w.object(|w| {
        w.field_str("schema", "weavon.redact")
            .field_str("schema_version", "1.0")
            .field_str("job_id", id)
            .field_str("status", status);
    });
    crate::write_output(w.into_string().as_bytes())?;
    Ok(i32::from(status == "failed"))
}

#[inline(never)]
pub(super) fn private_output(path: &Path) -> Result<()> {
    if path == Path::new("-")
        || path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("undo"))
        || check_output_file(&path.to_string_lossy(), "-o takes")?.is_some()
    {
        return Err(app_err!("Redaction requires a new output file."));
    }
    Ok(())
}

#[inline(never)]
fn destination<'a>(
    input: &str,
    output: Option<&'a str>,
    machine: bool,
    dry_run: bool,
) -> Result<Option<&'a str>> {
    refuse_output_over_input(input, output)?;
    let file = output.filter(|p| *p != "-");
    if !dry_run {
        match file {
            Some(path) => private_output(Path::new(path))?,
            None if machine => return Err(opt_err!("Give a new output path with --json.")),
            None => {}
        }
    }
    Ok(file)
}

#[inline(never)]
pub(super) fn require_matches<'a>(
    unmatched: &[usize],
    named: impl Fn(usize) -> Option<&'a str>,
) -> Result<()> {
    if unmatched.is_empty() {
        return Ok(());
    }
    let mut error = weavon::error::no_match();
    if let Error::App(message) = &mut error {
        for term in unmatched.iter().copied().filter_map(named) {
            let _ = write!(message, " --term {term:?}");
        }
    }
    Err(error.into())
}

#[inline(never)]
pub(super) fn run(arguments: &[String], json: crate::JsonMode) -> Result<i32> {
    let mut args = Args::new("redact", arguments);
    let mut rule = RedactOptions::default();
    let mut file_terms = Vec::new();
    let mut read = LoadOptions::default();
    let (mut input, mut output, mut to) = (None, None, None);
    let mut report_format = (json == crate::JsonMode::Output).then_some(true);
    let mut dry_run = false;
    let mut verify = false;
    let mut context = Context::new(ConfiguredNativeHost::new(NetworkPolicy::Disabled).boxed());
    context.set_compat_mode(CompatMode::Native);
    context.limits.max_nesting_depth = crate::CLI_MAX_NESTING_DEPTH;
    while let Some(arg) = args.next_arg() {
        match arg {
            Arg::Positional(path) if input.is_none() => input = Some(path),
            Arg::Positional(path) => return Err(args.extra(path)),
            Arg::Option(name) => weavon::ast::match_name! { name,
                "-f" | "--from" => read.from = Some(args.text()?),
                "-t" | "--to" => to = Some(args.text()?),
                "-o" | "--output" => output = Some(args.text()?),
                "--profile" => {
                    rule.profile = weavon::ast::match_name! { args.text()?,
                        "pii" => RedactProfile::Pii,
                        "secrets" => RedactProfile::Secrets,
                        "metadata" => RedactProfile::Metadata,
                        "all" | "full" => RedactProfile::All,
                        _ => {
                            return Err(opt_err!("Use pii, secrets, metadata or all with --profile."));
                        }
                    };
                },
                "--term" => match args.text()? {
                    term if term.trim().is_empty() => {
                        return Err(opt_err!("--term needs a value."));
                    }
                    term => rule.terms.push(term.to_owned()),
                },
                "--terms-file" => {
                    let mut terms = terms_of_file(args.text()?, &mut context)?;
                    file_terms.append(&mut terms);
                },
                "--pattern" => rule.patterns.push(args.text()?.to_owned()),
                "--replacement" => rule.replacement = Some(args.text()?.to_owned()),
                "--report" => {
                    report_format = Some(match args.text()? {
                        "text" => false,
                        "json" => true,
                        _ => return Err(opt_err!("Use text or json with --report.")),
                    });
                },
                "--ignore-case"
                | "--case-insensitive"
                | "--typed-placeholders"
                | "--dry-run"
                | "--scrub-metadata"
                | "--verify" => {
                    args.flag()?;
                    weavon::ast::match_name! { name,
                        "--ignore-case" | "--case-insensitive" => rule.case_insensitive = true,
                        "--typed-placeholders" => rule.typed_placeholders = true,
                        "--scrub-metadata" => rule.scrub_metadata = true,
                        "--verify" => verify = true,
                        _ => dry_run = true,
                    }
                },
                _ => return Err(args.unknown()),
            },
        }
    }
    let named = match (json, report_format) {
        (crate::JsonMode::Off, None) => rule.terms.len(),
        _ => 0,
    };
    rule.terms.append(&mut file_terms);
    if dry_run && verify {
        return Err(opt_err!(
            "--verify cannot be combined with --dry-run because no output is written."
        ));
    }
    let input = input.ok_or_else(|| opt_err!("Specify an input for redact."))?;
    let machine = json == crate::JsonMode::Output;
    let output_file = destination(input, output, machine, dry_run)?;
    let job = job_id()?;
    let input_bytes = read_bytes(Some(input), &mut context)?;
    let input_name = if input == "-" { "" } else { input };
    let (extra_tokens, extra_metadata) = if verify {
        harvest_input_sensitive_artifacts(&input_bytes)
    } else {
        (Vec::new(), Vec::new())
    };
    let loaded = load_bytes(&input_bytes, input_name, &read, &mut context)?;
    let scrubs_metadata =
        rule.scrub_metadata || matches!(rule.profile, RedactProfile::Metadata | RedactProfile::All);
    let omitted = (loaded.format == FormatId::Docx.as_str())
        .then(|| OmittedParts::of(&input_bytes, &context, scrubs_metadata))
        .transpose()?;
    let mut doc = loaded.doc;
    let json_on_stderr =
        report_format == Some(true) && !dry_run && output.is_none_or(|path| path == "-");
    if !json_on_stderr && !machine {
        note_diagnostics(&context);
    }
    load_images(&mut doc, input, &mut context);
    let from_name = output.and_then(crate::convert::format_from_extension);
    let spec = FormatSpec::parse(to.or(from_name).unwrap_or("markdown"));
    let is_pdf_edit =
        spec.name == FormatId::Pdf && weavon_cos::Version::from_header(&input_bytes).is_some();
    let (mut outcome, unmatched) = redact_with_unmatched(&mut doc, &mut context.media, &rule)?;
    #[cfg(feature = "pdf-edit")]
    let unmatched = if is_pdf_edit {
        super::pdf::redact::add_hidden_matches(&input_bytes, &rule, &mut outcome)?
    } else {
        unmatched
    };
    let named = &rule.terms[..named];
    require_matches(&unmatched, |i| named.get(i).map(String::as_str))?;
    outcome.redacted_tokens.extend(extra_tokens);
    outcome.removed_metadata_values.extend(extra_metadata);
    let unchecked = unchecked_images(&context.media);
    prepare_report(
        &mut outcome.report,
        omitted.as_ref(),
        unchecked,
        !machine && report_format != Some(true),
    );
    let text_of = |verification, json| {
        report_text(
            &outcome.report,
            unchecked,
            omitted.as_ref(),
            verification,
            &job,
            json,
        )
    };
    if dry_run {
        if machine {
            return receipt(&job, "dry_run");
        }
        let text = text_of(None, report_format == Some(true));
        crate::write_output(text.as_bytes())?;
        return Ok(0);
    }
    let mut reads = CapabilityPolicy::deny_all();
    if let Some(folder) = input_folder(input) {
        reads = reads.allow_read_root(folder.to_string_lossy());
    }
    let inner = Box::new(ScopedNativeHost::new());
    context.replace_host(crate::cached_host(inner, BatchCache::new(), Some(reads)));
    let noted = context.diagnostics().len();
    let bytes = if is_pdf_edit {
        let tokens = &outcome.redacted_tokens;
        let (bytes, messages) = pdf_in_place(input_bytes, &rule, tokens, scrubs_metadata)?;
        if let Some(messages) = messages.filter(|_| !json_on_stderr && !machine) {
            note(&messages);
        }
        bytes
    } else {
        redacted_bytes(&mut doc, &spec, scrubs_metadata, &mut context)?
    };
    if !json_on_stderr && !machine {
        note_diagnostics_from(&context, noted);
    }
    let verification = verify
        .then(|| {
            verify_redacted_output(
                &bytes,
                &spec.name,
                &rule,
                &outcome.redacted_tokens,
                &outcome.removed_metadata_values,
            )
        })
        .transpose()?;
    let passed = verification.as_ref().is_none_or(|ver| ver.passed);
    if passed {
        if let Some(path) = output_file {
            super::document::write_new_output(path, &bytes)?;
        } else {
            write_regular_output(output, &bytes, "-o takes")?;
        }
    }
    if machine {
        return receipt(&job, if passed { "written" } else { "failed" });
    }
    let text = match (report_format, &verification) {
        (Some(json), ver) => Some(text_of(ver.as_ref(), json)),
        (None, Some(ver)) => Some(ver.format_human()),
        (None, None) => None,
    };
    if let Some(text) = text {
        if output_file.is_some() && (passed || report_format.is_some()) {
            crate::write_output(text.as_bytes())?;
        } else {
            crate::stderr::text(&text).map_err(|e| crate::io_error("<stderr>", "hPutStr", &e))?;
        }
    }

    Ok(i32::from(!passed))
}

fn prepare_report(
    report: &mut RedactReport,
    omitted: Option<&OmittedParts>,
    unchecked: usize,
    warn: bool,
) {
    if let Some(parts) = omitted {
        report.comments += parts
            .kinds
            .iter()
            .find(|part| part.key == "comments")
            .map_or(0, |part| part.count);
        if warn {
            parts.warn();
        }
    }
    if warn {
        warn_about_images(unchecked, report.skipped_images);
    }
}

fn terms_of_file(path: &str, context: &mut Context) -> Result<Vec<String>> {
    if path == "-" {
        return Err(opt_err!("Specify a file path for --terms-file."));
    }
    let bytes = read_bytes(Some(path), context)?;
    let text =
        std::str::from_utf8(&bytes).map_err(|_| opt_err!("The terms file must use UTF-8."))?;
    let lines = text.trim_start_matches('\u{feff}').lines();
    let terms: Vec<String> = lines
        .filter(|line| !line.trim().is_empty())
        .map(str::to_owned)
        .collect_vec();
    if terms.is_empty() {
        return Err(opt_err!("The terms file has no terms."));
    }
    Ok(terms)
}

/// Removes the matches from a PDF in its pages, so the layout, the images and
/// the form fields stay. A placeholder text would change the layout.
fn pdf_in_place(
    input: Vec<u8>,
    rule: &RedactOptions,
    tokens: &[String],
    scrubs_metadata: bool,
) -> Result<(Vec<u8>, Option<String>)> {
    #[cfg(feature = "pdf-edit")]
    if rule.replacement.is_none() && !rule.typed_placeholders {
        return super::pdf::redact::redact_in_place(
            input,
            tokens,
            rule.case_insensitive,
            scrubs_metadata,
        );
    }
    #[cfg(not(feature = "pdf-edit"))]
    let _ = (input, rule, tokens, scrubs_metadata);
    Err(opt_err!(
        "weavon redact keeps the pages, images and form fields of a PDF only when it removes the matches in place, with no --replacement or --typed-placeholders text. Use weavon pdf redact for a PDF, or write another format with -o."
    ))
}

/// Writes the redacted document in the output format. A DOCX output gets a
/// deep scrub, and a Markdown output keeps the metadata as front matter.
fn redacted_bytes(
    doc: &mut Pandoc,
    spec: &FormatSpec,
    scrubs_metadata: bool,
    context: &mut Context,
) -> Result<Vec<u8>> {
    let mode = CompatMode::Native;
    Ok(if spec.name == FormatId::Pdf {
        let mut options = WriterOptions::default();
        if scrubs_metadata {
            // PDF/UA-1 and PDF/A-2u fallback title synthesis can copy the first
            // heading into Info /Title and XMP dc:title. Claim only PDF/A-2u
            // and suppress fallback title synthesis so scrubbed metadata stays empty.
            for (name, value) in [("pdf-standard", "a-2u"), ("weavon-suppress-title", "true")] {
                options
                    .variables
                    .insert(name, weavon_templates::Val::text(value));
            }
        }
        weavon_pdf::write_embedded_pdf_from_writer_options(doc, &options, context)?
    } else {
        if matches!(
            FormatId::from_name(spec.name.as_str()),
            Some(
                FormatId::Markdown
                    | FormatId::Html
                    | FormatId::Html4
                    | FormatId::Html5
                    | FormatId::Commonmark
                    | FormatId::Gfm
            )
        ) {
            embed_images(doc, context);
        }
        let writer = formats::writer_with_mode(&spec.name, mode).ok_or_else(|| {
            if FormatId::from_name(&spec.name).is_none() {
                return Error::UnknownWriter(spec.name.clone());
            }
            opt_err!("weavon redact cannot write {}. Use -o or -t with a format such as docx, pdf, html or markdown.", spec.name)
            .into()
        })?;
        let mut options = WriterOptions::default();
        options.extensions = spec.extensions_with_mode(mode)?;
        options.wrap_text = weavon::WrapOption::WrapNone;
        let body = match writer.write(doc, &options, context)? {
            weavon::Output::Text(text) => {
                let mut text = text.into_string();
                if !text.is_empty() && !text.ends_with('\n') {
                    text.push('\n');
                }
                text.into_bytes()
            }
            weavon::Output::Binary(bytes) => bytes,
        };
        if spec.name == FormatId::Docx {
            deep_scrub_docx(&body, scrubs_metadata)?
        } else if matches!(
            FormatId::from_name(spec.name.as_str()),
            Some(FormatId::Markdown | FormatId::Commonmark | FormatId::CommonmarkX | FormatId::Gfm)
        ) && options.extensions.contains(Extension::YamlMetadataBlock)
            && !doc.meta.0.is_empty()
        {
            let mut fields = JsonWriter::pretty(2);
            fields.try_object(|out| {
                for (key, value) in &doc.meta.0 {
                    out.try_field(key, |out| {
                        write_metadata(out, value, &writer, &options, context)
                    })?;
                }
                Ok::<_, Error>(())
            })?;
            // JSON flow mappings are valid YAML and quote every key and string.
            let mut front_matter =
                weavon_data::concat3("---\n", fields.as_str(), "\n---\n\n").into_bytes();
            front_matter.extend(body);
            front_matter
        } else {
            body
        }
    })
}

fn write_metadata(
    out: &mut JsonWriter,
    value: &MetaValue,
    writer: &Writer,
    options: &WriterOptions,
    context: &mut Context,
) -> Result<()> {
    let blocks = match value {
        MetaValue::MetaMap(map) => {
            out.try_object(|out| {
                for (key, value) in map {
                    out.try_field(key, |out| {
                        write_metadata(out, value, writer, options, context)
                    })?;
                }
                Ok::<_, Error>(())
            })?;
            return Ok(());
        }
        MetaValue::MetaList(list) => {
            out.try_array(|out| {
                for value in list {
                    out.try_item(|out| write_metadata(out, value, writer, options, context))?;
                }
                Ok::<_, Error>(())
            })?;
            return Ok(());
        }
        MetaValue::MetaBool(value) => {
            out.bool(*value);
            return Ok(());
        }
        MetaValue::MetaString(text) => {
            out.str(text);
            return Ok(());
        }
        MetaValue::MetaBlocks(blocks) => blocks.clone(),
        MetaValue::MetaInlines(inlines) => vec![Block::Plain(inlines.clone())],
    };
    let doc = Pandoc {
        blocks,
        ..Pandoc::default()
    };
    let bytes = writer.write(&doc, options, context)?.into_bytes();
    let text = std::str::from_utf8(&bytes)
        .map_err(|_| app_err!("The Markdown writer returned invalid UTF-8."))?;
    out.str(if matches!(value, MetaValue::MetaInlines(_)) {
        text.trim_end_matches('\n')
    } else {
        text
    });
    Ok(())
}

fn input_folder(input: &str) -> Option<&Path> {
    if input == "-" {
        return None;
    }
    let folder = Path::new(input).parent();
    folder
        .filter(|path| !path.as_os_str().is_empty())
        .or(Some(Path::new(".")))
}

fn load_images(doc: &mut Pandoc, input: &str, context: &mut Context) {
    let base = input_folder(input).and_then(|folder| folder.canonicalize().ok());
    let mut total: u64 = context
        .media
        .iter()
        .map(|(_, item)| item.contents.len() as u64)
        .sum();
    let mut names = HashMap::new();
    let mut index = 0;
    walk::walk_inlines_mut(doc, |inline| {
        let Inline::Image(image) = inline else { return };
        let url = &mut image.2.url;
        if let Some(name) = names.get(url) {
            *url = weavon::Text::clone(name);
            return;
        }
        if context.media.get(url).is_some() {
            return;
        }
        if let Some(path) = url.strip_prefix("./")
            && context.media.get(path).is_some()
        {
            *url = path.into_text();
            return;
        }
        if crate::convert::is_http_url(url) {
            return;
        }
        let max = context
            .limits
            .max_archive_size
            .saturating_sub(total)
            .min(context.limits.max_resource_size);
        let item = if url.starts_with("data:") {
            decode_data_uri(url, max)
                .and_then(|(mime, bytes)| image_extension(&mime).map(|ext| (mime, ext, bytes)))
        } else {
            base.as_deref()
                .and_then(|base| read_local_image(base, url, max, context))
        };
        if let Some((mime, ext, contents)) = item {
            total += contents.len() as u64;
            let key: weavon::Text = loop {
                index += 1;
                let name = weavon::ast::join_text!("media/redacted-", index, ".", ext);
                if context.media.get(&name).is_none() {
                    break name.into_text();
                }
            };
            context.media.insert(
                key.clone(),
                MediaItem {
                    mime_type: mime.into_text(),
                    contents,
                },
            );
            names.insert(url.clone(), key.clone());
            *url = key;
        } else {
            // Do not pass an unchecked path to a writer that loads image files.
            *inline = Inline::span(std::mem::take(&mut image.0), std::mem::take(&mut image.1));
        }
    });
}

fn image_extension(mime: &str) -> Option<&'static str> {
    weavon::ast::match_name! { mime,
        "image/jpeg" => Some("jpg"),
        "image/png" => Some("png"),
        "image/gif" => Some("gif"),
        _ => None,
    }
}

fn read_local_image(
    base: &Path,
    url: &str,
    max: u64,
    context: &mut Context,
) -> Option<(String, &'static str, Vec<u8>)> {
    let decoded = String::from_utf8(decode_percent_bytes(url, url.len())?).ok()?;
    let relative = Path::new(&decoded);
    if relative.has_root() || decoded.contains([':', '\\']) {
        return None;
    }
    let mime = mime_from_extension(&decoded)?;
    let ext = image_extension(mime)?;
    let path = base.join(relative).canonicalize().ok()?;
    if path == base || !path.starts_with(base) || !path.is_file() {
        return None;
    }
    let limit = usize::try_from(max).unwrap_or(usize::MAX);
    let bytes = context
        .host()
        .read_file_limited(path.to_str()?, limit)
        .ok()?;
    Some((mime.to_owned(), ext, bytes))
}

fn embed_images(doc: &mut Pandoc, context: &Context) {
    walk::walk_inlines_mut(doc, |inline| {
        if let Inline::Image(image) = inline
            && let Some(item) = context.media.get(&image.2.url)
            && item.mime_type.starts_with("image/")
            && item
                .mime_type
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"/+.-".contains(&b))
        {
            image.2.url = weavon::ast::join_text!(
                "data:",
                item.mime_type,
                ";base64,",
                base64_encode(&item.contents)
            )
            .into_text();
        }
    });
}

fn unchecked_images(media: &weavon::MediaBag) -> usize {
    let unchecked = |item: &weavon::MediaItem| {
        if item.mime_type == "image/svg+xml" {
            verify::has_unchecked_data_image(&item.contents)
        } else {
            scrub_image_metadata(&item.contents).is_none()
        }
    };
    media.iter().filter(|(_, item)| unchecked(item)).count()
}

fn warn_about_images(unchecked: usize, skipped: usize) {
    if unchecked != 0 {
        note(&weavon_data::concat2(
            "Warning: ",
            &unchecked_warning(unchecked),
        ));
    }
    if skipped != 0 {
        note(&say!(
            "Warning: Omitted {} malformed images during redaction.",
            skipped.to_string()
        ));
    }
}

fn unchecked_warning(count: usize) -> String {
    say!(
        "redact cannot check {} image(s). An image that is not JPEG, PNG, GIF or SVG can keep text and metadata.",
        count.to_string()
    )
}

#[inline(never)]
fn report_text(
    report: &RedactReport,
    unchecked_images: usize,
    omitted: Option<&OmittedParts>,
    verification: Option<&VerificationReport>,
    job: &str,
    json: bool,
) -> String {
    let mut text = if json {
        let mut out = JsonWriter::new();
        out.object(|w| {
            w.field_str("schema", "weavon.redact")
                .field_str("schema_version", "1.0")
                .field_str("job_id", job);
            w.field("counts", |w| {
                w.object(|w| {
                    for (key, count) in &report.counts {
                        if matches!(*key, "TERM" | "PATTERN" | "SECRET") {
                            continue;
                        }
                        w.field_usize(&key.to_ascii_lowercase(), *count);
                    }
                });
            });
            w.field("metadata_keys", |w| {
                w.array(|w| {
                    for key in &report.metadata_keys {
                        w.item_str(key);
                    }
                });
            });
            w.field_usize("exif_images", report.exif_images);
            w.field_usize("other_scrubbed_images", report.other_scrubbed_images);
            w.field_usize("skipped_images", report.skipped_images);
            let mut warning = String::new();
            if report.skipped_images != 0 {
                warning.push_str(cold!("Omitted malformed images during redaction. "));
            }
            if unchecked_images != 0 {
                warning.push_str(&unchecked_warning(unchecked_images));
            }
            if !warning.is_empty() {
                w.field_str("warning", warning.trim_end());
            }
            w.field_usize("unchecked_images", unchecked_images);
            w.field_usize("comments", report.comments);
            if let Some(parts) = omitted {
                w.field("omitted_parts", |w| {
                    w.object(|w| {
                        for &OmittedKind { key, count, .. } in &parts.kinds {
                            if count > 0
                                || !weavon::ast::is_name!(
                                    key,
                                    "charts" | "smartart" | "macros" | "thumbnails"
                                )
                            {
                                w.field_usize(key, count);
                            }
                        }
                    });
                });
            }
            if let Some(ver) = verification {
                w.field("verification", |w| {
                    w.object(|w| {
                        w.field_bool("passed", ver.passed);
                        w.field_str("format", &ver.format);
                        w.field("checks", |w| {
                            w.array(|w| {
                                for check in &ver.checks {
                                    w.item_str(check);
                                }
                            });
                        });
                        w.field("leaks", |w| {
                            w.array(|w| {
                                for leak in &ver.leaks {
                                    w.item(|w| {
                                        w.object(|w| {
                                            w.field_str("category", &leak.category);
                                        });
                                    });
                                }
                            });
                        });
                    });
                });
            }
        });
        out.into_string()
    } else {
        let mut text = String::new();
        for (key, count) in &report.counts {
            if matches!(*key, "TERM" | "PATTERN" | "SECRET") {
                continue;
            }
            text.push_str(key);
            text.push(' ');
            weavon_data::push_usize(&mut text, *count);
            text.push('\n');
        }
        for (name, count) in [
            ("Metadata keys", report.metadata_keys.len()),
            ("JPEG images", report.exif_images),
            (cold!("PNG and GIF images"), report.other_scrubbed_images),
            (cold!("Omitted malformed images"), report.skipped_images),
            ("Unchecked images", unchecked_images),
        ] {
            text.push_str(name);
            text.push(' ');
            weavon_data::push_usize(&mut text, count);
            text.push('\n');
        }
        text.push_str("Comments ");
        weavon_data::push_usize(&mut text, report.comments);
        if let Some(parts) = omitted {
            for OmittedKind { name, count, .. } in &parts.kinds {
                weavon_data::push_slices(&mut text, &["\nOmitted ", name, "s "]);
                weavon_data::push_usize(&mut text, *count);
            }
        }
        if let Some(ver) = verification {
            text.push('\n');
            text.push_str(ver.format_human().trim_end_matches('\n'));
        }
        text
    };
    text.push('\n');
    text
}
