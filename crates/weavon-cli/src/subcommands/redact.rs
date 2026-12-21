//! Redacts a document and writes a report with counts.

#![forbid(unsafe_code)]

use crate::CliResult;
use weavon::shared::IntoText;
mod docx;
mod markup;
mod verify;

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use weavon::ast::SortCold as _;

use weavon::ast::json::JsonWriter;
use weavon::ast::{Block, Inline, MetaValue, Pandoc, walk};
use weavon::cache::{BatchCache, CachedHost};
use weavon::redact::{
    RedactOptions, RedactProfile, RedactReport, RedactionLeak, RedactionVerifier,
    image_metadata_leaks, redact_document_with_tokens, scrub_image_metadata,
};
use weavon::{
    CapabilityPolicy, CompatMode, ConfiguredNativeHost, Context, Error, Extension, FormatId,
    FormatSpec, MediaItem, NetworkPolicy, ReaderOptions, Result, ScopedNativeHost, Writer,
    WriterOptions, formats,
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
pub use docx::deep_scrub_docx;
use docx::{
    DC_NS, OmittedKind, OmittedParts, WML_FORBIDDEN_COMMENTS, WML_FORBIDDEN_REVISIONS,
    decode_xml_bytes, harvest_input_sensitive_artifacts, has_jpeg_png_or_gif_signature,
    is_app_metadata, is_core_metadata, is_ns_element, is_wml_element, open_package, part_names,
    read_part,
};
pub use verify::{VerificationReport, verify_redacted_output};

const OPTIONS: &str = "from to output profile scrub-metadata term terms-file ignore-case case-insensitive pattern replacement typed-placeholders report dry-run verify";

#[inline(never)]
pub(super) fn run(arguments: &[String]) -> Result<i32> {
    let mut args = Args::new("redact", OPTIONS, arguments);
    let mut rule = RedactOptions::default();
    let mut read = LoadOptions::default();
    let (mut input, mut output, mut to) = (None, None, None);
    let mut report_format = None;
    let mut dry_run = false;
    let mut verify = false;
    let mut context = Context::new(ConfiguredNativeHost::new(NetworkPolicy::Disabled).boxed());
    context.set_compat_mode(CompatMode::Native);
    context.limits.max_nesting_depth = crate::CLI_MAX_NESTING_DEPTH;
    while let Some(arg) = args.next_arg() {
        match arg {
            Arg::Positional(path) if input.is_none() => input = Some(path),
            Arg::Positional(path) => return Err(args.extra(&path)),
            Arg::Option(name, value) => weavon::ast::match_name! { name,
                "-f" | "--from" => read.from = Some(args.value(name, value)?),
                "-t" | "--to" => to = Some(args.value(name, value)?),
                "-o" | "--output" => output = Some(args.value(name, value)?),
                "--profile" => {
                    rule.profile = weavon::ast::match_name! { args.text(name, value)?,
                        "pii" => RedactProfile::Pii,
                        "secrets" => RedactProfile::Secrets,
                        "metadata" => RedactProfile::Metadata,
                        "all" | "full" => RedactProfile::All,
                        _ => {
                            return Err(crate::opt_err(
                                "Use pii, secrets, metadata or all with --profile.",
                            ));
                        }
                    };
                },
                "--term" => rule.terms.push(args.value(name, value)?),
                "--terms-file" => {
                    let path = args.value(name, value)?;
                    if path == "-" {
                        return Err(crate::opt_err("Specify a file path for --terms-file."));
                    }
                    let bytes = read_bytes(Some(&path), &mut context)?;
                    let terms = std::str::from_utf8(&bytes)
                        .map_err(|_| crate::opt_err("The terms file must use UTF-8."))?;
                    rule.terms.extend(
                        terms
                            .trim_start_matches('\u{feff}')
                            .lines()
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned),
                    );
                },
                "--pattern" => rule.patterns.push(args.value(name, value)?),
                "--replacement" => rule.replacement = Some(args.value(name, value)?),
                "--report" => {
                    report_format = Some(match args.text(name, value)? {
                        "text" => false,
                        "json" => true,
                        _ => return Err(crate::opt_err("Use text or json with --report.")),
                    });
                },
                "--ignore-case"
                | "--case-insensitive"
                | "--typed-placeholders"
                | "--dry-run"
                | "--scrub-metadata"
                | "--verify" => {
                    args.flag(name, value)?;
                    weavon::ast::match_name! { name,
                        "--ignore-case" | "--case-insensitive" => rule.case_insensitive = true,
                        "--typed-placeholders" => rule.typed_placeholders = true,
                        "--scrub-metadata" => rule.scrub_metadata = true,
                        "--verify" => verify = true,
                        _ => dry_run = true,
                    }
                },
                _ => return Err(args.unknown(name)),
            },
        }
    }
    if dry_run && verify {
        return Err(crate::opt_err(
            "--verify cannot be combined with --dry-run because no output is written.",
        ));
    }
    let input = input.ok_or_else(|| crate::opt_err("Specify an input for redact."))?;
    refuse_output_over_input(&input, output.as_deref())?;
    let input_bytes = read_bytes(Some(&input), &mut context)?;
    let input_name = if input == "-" { "" } else { input.as_str() };
    let (extra_tokens, extra_metadata) = if verify {
        harvest_input_sensitive_artifacts(&input_bytes)
    } else {
        (Vec::new(), Vec::new())
    };
    let loaded = load_bytes(&input_bytes, input_name, &read, &mut context)?;
    let omitted = (loaded.format == FormatId::Docx.as_str())
        .then(|| OmittedParts::of(&input_bytes, &context))
        .transpose()?;
    let mut doc = loaded.doc;
    let json_on_stderr =
        report_format == Some(true) && !dry_run && output.as_deref().is_none_or(|path| path == "-");
    if !json_on_stderr {
        note_diagnostics(&context);
    }
    load_images(&mut doc, &input, &mut context);
    let mut outcome = redact_document_with_tokens(&mut doc, &mut context.media, &rule)?;
    outcome.redacted_tokens.extend(extra_tokens);
    outcome.removed_metadata_values.extend(extra_metadata);
    if let Some(parts) = &omitted {
        outcome.report.comments += parts.comments;
        if report_format != Some(true) {
            parts.warn();
        }
    }
    let report = &outcome.report;
    let unchecked_images = unchecked_images(&context.media);
    if report_format != Some(true) {
        warn_about_images(unchecked_images, report.skipped_images);
    }
    let text_of = |verification, json| {
        report_text(
            report,
            unchecked_images,
            omitted.as_ref(),
            verification,
            json,
        )
    };
    if dry_run {
        let text = text_of(None, report_format == Some(true));
        crate::write_stdout(text.as_bytes())?;
        return Ok(0);
    }
    let format = to
        .as_deref()
        .or_else(|| {
            output
                .as_deref()
                .and_then(crate::convert::format_from_extension)
        })
        .unwrap_or("markdown");
    let spec = FormatSpec::parse(format);
    let scrubs_metadata =
        rule.scrub_metadata || matches!(rule.profile, RedactProfile::Metadata | RedactProfile::All);
    let mut reads = CapabilityPolicy::deny_all();
    if let Some(folder) = input_folder(&input) {
        reads = reads.allow_read_root(folder.to_string_lossy());
    }
    let host = CachedHost::new(ScopedNativeHost::new(), BatchCache::new()).with_read_policy(reads);
    context.replace_host(Box::new(host));
    let noted = context.diagnostics().len();
    let bytes = redacted_bytes(&mut doc, &spec, scrubs_metadata, &mut context)?;
    if !json_on_stderr {
        note_diagnostics_from(&context, noted);
    }
    let output_file = output.as_deref().filter(|path| *path != "-");
    let verification = if verify {
        let mut staged = match output_file {
            Some(path) => Some((path, write_staged_temp_file(path, &bytes)?)),
            None => None,
        };
        let written = match &staged {
            Some((path, file)) => std::fs::read(file.path())
                .map_err(|e| weavon::error::io_error(path, "withBinaryFile", &e))?,
            None => bytes,
        };
        let ver = verify_redacted_output(
            &written,
            &spec.name,
            &rule,
            &outcome.redacted_tokens,
            &outcome.removed_metadata_values,
        )?;
        if ver.passed {
            match &mut staged {
                Some((path, file)) => file.publish(path)?,
                None => crate::write_stdout(&written)?,
            }
        }
        Some(ver)
    } else {
        write_regular_output(output.as_deref(), &bytes, "-o takes")?;
        None
    };

    let passed = verification.as_ref().is_none_or(|ver| ver.passed);
    let text = match (report_format, &verification) {
        (Some(json), ver) => Some(text_of(ver.as_ref(), json)),
        (None, Some(ver)) => Some(ver.format_human()),
        (None, None) => None,
    };
    if let Some(text) = text {
        if output_file.is_some() && (passed || report_format.is_some()) {
            crate::write_stdout(text.as_bytes())?;
        } else {
            crate::stderr::text(&text)
                .map_err(|e| weavon::error::io_error("<stderr>", "hPutStr", &e))?;
        }
    }

    Ok(i32::from(!passed))
}

/// Writes the redacted document in the output format. A DOCX output gets a
/// deep scrub, and a Markdown output keeps the metadata as front matter.
fn redacted_bytes(
    doc: &mut Pandoc,
    spec: &FormatSpec,
    scrubs_metadata: bool,
    context: &mut Context,
) -> CliResult<Vec<u8>> {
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
            crate::opt_err(&weavon::ast::join_text!(
                "weavon redact cannot write ",
                spec.name,
                ". Use -o or -t with a format such as docx, pdf, html or markdown."
            ))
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

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Private staged temporary file next to the target output path.
/// Automatically deleted on drop unless explicitly published via [`Self::publish`].
struct StagedOutput {
    path: Option<PathBuf>,
}

impl StagedOutput {
    fn path(&self) -> &Path {
        self.path.as_deref().unwrap_or_else(|| Path::new(""))
    }

    fn publish(&mut self, dest: &str) -> CliResult<()> {
        let Some(temp) = self.path.as_ref() else {
            return Ok(());
        };
        std::fs::rename(temp, dest).map_err(|e| weavon::error::io_error(dest, "renameFile", &e))?;
        self.path = None;
        Ok(())
    }
}

impl Drop for StagedOutput {
    fn drop(&mut self) {
        if let Some(temp) = self.path.take() {
            let _ = std::fs::remove_file(temp);
        }
    }
}

fn write_staged_temp_file(dest: &str, bytes: &[u8]) -> CliResult<StagedOutput> {
    check_output_file(dest, "-o takes")?;
    let dest_path = Path::new(dest);
    let parent = dest_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if parent != Path::new(".") {
        std::fs::create_dir_all(parent).map_err(|e| {
            weavon::error::io_error(&parent.to_string_lossy(), "createDirectory", &e)
        })?;
    }
    let pid = std::process::id();
    for _ in 0..128 {
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(weavon::ast::join_text!(
            ".weavon-redact-verify-",
            pid,
            "-",
            seq,
            ".tmp"
        ));
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            opts.mode(0o600);
        }
        match opts.open(&candidate) {
            Ok(mut file) => {
                let staged = StagedOutput {
                    path: Some(candidate),
                };
                file.write_all(bytes)
                    .and_then(|()| file.flush())
                    .map_err(|e| weavon::error::io_error(dest, "withFile", &e))?;
                return Ok(staged);
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(weavon::error::io_error(dest, "withFile", &err).into()),
        }
    }
    Err(
        crate::app_err("Could not create a unique temporary staging file for redact --verify.")
            .into(),
    )
}

fn write_metadata(
    out: &mut JsonWriter,
    value: &MetaValue,
    writer: &Writer,
    options: &WriterOptions,
    context: &mut Context,
) -> CliResult<()> {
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
        .map_err(|_| crate::app_err("The Markdown writer returned invalid UTF-8."))?;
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
        note(&weavon_data::concat3(
            "Warning: Omitted ",
            &skipped.to_string(),
            " malformed images during redaction.",
        ));
    }
}

fn unchecked_warning(count: usize) -> String {
    weavon_data::concat3(
        "redact cannot check ",
        &count.to_string(),
        " image(s). An image that is not JPEG, PNG, GIF or SVG can keep text and metadata.",
    )
}

fn report_text(
    report: &RedactReport,
    unchecked_images: usize,
    omitted: Option<&OmittedParts>,
    verification: Option<&VerificationReport>,
    json: bool,
) -> String {
    let mut text = if json {
        let mut out = JsonWriter::new();
        out.object(|w| {
            w.field("counts", |w| {
                w.object(|w| {
                    for (key, count) in &report.counts {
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
                warning.push_str("Omitted malformed images during redaction. ");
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
                                            w.field_str("location", &leak.location);
                                            w.field_str("category", &leak.category);
                                            w.field_str("detail", &leak.detail);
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
            let _ = writeln!(text, "{key} {count}");
        }
        for (name, count) in [
            ("Metadata keys", report.metadata_keys.len()),
            ("JPEG images", report.exif_images),
            ("PNG and GIF images", report.other_scrubbed_images),
            ("Omitted malformed images", report.skipped_images),
            ("Unchecked images", unchecked_images),
        ] {
            let _ = writeln!(text, "{name} {count}");
        }
        let _ = write!(text, "Comments and change markers {}", report.comments);
        if let Some(parts) = omitted {
            for OmittedKind { name, count, .. } in &parts.kinds {
                let _ = write!(text, "\nOmitted {name}s {count}");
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
