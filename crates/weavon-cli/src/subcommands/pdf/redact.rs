use std::path::Path;

use weavon::ast::{Block, Inline, Pandoc};
use weavon::byte_source::{ByteSource, SliceSource};
use weavon::redact::{RedactOptions as Rule, RedactOutcome, redact_document_with_tokens};
use weavon::{Error, MediaBag, Result};
use weavon_cos::{
    CosDoc, CosError, Dict, IncrementalWriter, LeakPlace, ObjRef, Object, Rect, RedactOptions,
    RedactTarget, RedactionReport, StandardClaims, redact_pdf, remaining_text, verify_redaction,
};

use super::edit::{failed, limits};
use super::flags::{Flags, usage};
use super::{MAX_BYTES, claims};
use crate::subcommands::publish::read;

pub(super) fn targets(flags: &Flags<'_>) -> Result<Vec<RedactTarget>> {
    let mut targets: Vec<RedactTarget> = flags
        .all("--term")
        .map(|text| RedactTarget::Text {
            text: text.into(),
            ignore_case: true,
        })
        .collect();
    for rect in flags.all("--rect") {
        targets.push(region(rect).ok_or_else(|| {
            Error::Option(
                weavon::ast::join_text!(
                    "Give --rect as PAGE:LEFT,BOTTOM,RIGHT,TOP, not ",
                    rect,
                    "."
                )
                .into(),
            )
        })?);
    }
    if targets.is_empty() {
        return Err(usage());
    }
    Ok(targets)
}

fn region(text: &str) -> Option<RedactTarget> {
    let (page, coords) = text.split_once(':')?;
    let numbers = coords
        .split(',')
        .map(|n| n.trim().parse::<f64>().ok())
        .collect::<Option<Vec<_>>>()?;
    let [x0, y0, x1, y1] = numbers[..] else {
        return None;
    };
    Some(RedactTarget::Region {
        page: page.trim().parse().ok()?,
        rect: Rect::new(x0, y0, x1, y1)?,
    })
}

fn damaged(error: CosError) -> Error {
    match error {
        CosError::Malformed { .. } => failed(format_args!(
            "{error}. Run weavon pdf repair FILE -o FIXED.pdf, then redact FIXED.pdf"
        )),
        error => failed(error),
    }
}

fn text_targets(terms: &[String], ignore_case: bool) -> Vec<RedactTarget> {
    let terms = terms.iter().filter(|term| !term.trim().is_empty());
    terms
        .map(|text| RedactTarget::Text {
            text: text.clone(),
            ignore_case,
        })
        .collect()
}

pub(crate) fn add_hidden_matches(
    input: &[u8],
    rule: &Rule,
    outcome: &mut RedactOutcome,
) -> Result<()> {
    let source = SliceSource(input);
    let doc = CosDoc::open(&source, limits(false)).map_err(damaged)?;
    let known = text_targets(&outcome.redacted_tokens, rule.case_insensitive);
    let texts = remaining_text(&doc, &known).map_err(failed)?.texts;
    let block = |text: String| Block::Plain(vec![Inline::Str(text.into())]);
    let mut hidden = Pandoc {
        blocks: texts.into_iter().map(block).collect(),
        ..Pandoc::default()
    };
    let found = redact_document_with_tokens(&mut hidden, &mut MediaBag::default(), rule)?;
    outcome.redacted_tokens.extend(found.redacted_tokens);
    for (name, count) in found.report.counts {
        *outcome.report.counts.entry(name).or_default() += count;
    }
    Ok(())
}

pub(crate) fn redact_in_place(
    input: Vec<u8>,
    terms: &[String],
    ignore_case: bool,
    scrub_metadata: bool,
) -> Result<(Vec<u8>, Option<String>)> {
    let input = [SliceSource(input)];
    let mut scrubbed = None;
    if scrub_metadata {
        let doc = CosDoc::open(&input[0], limits(false)).map_err(damaged)?;
        scrubbed = Some(SliceSource(without_metadata(&doc).map_err(failed)?));
    }
    let source = scrubbed.as_ref().unwrap_or(&input[0]);
    let doc = CosDoc::open(source, limits(false)).map_err(damaged)?;
    let targets = text_targets(terms, ignore_case);
    let mut out = Vec::new();
    let mut options = RedactOptions::default();
    options.image_metadata = true;
    let stats = redact_pdf(&doc, &targets, &options, &mut out).map_err(failed)?;
    if stats.unchecked != 0 {
        return Err(failed(
            "The redaction could not read or change a stream of the PDF, so a match can remain in the file. Nothing was written.",
        ));
    }
    let mut messages = claims::settle(&mut out)?;
    let source = [SliceSource(out)];
    let new = CosDoc::open(&source[0], limits(false)).map_err(failed)?;
    let rest = remaining_text(&new, &targets).map_err(failed)?;
    if rest.holds_target {
        return Err(failed(
            "A match remains in the PDF after the redaction. Nothing was written.",
        ));
    }
    if let Some(r) = rest.unchecked.first() {
        return Err(failed(format_args!(
            "The redaction could not read object {} of the new PDF, so a match can remain in the file. Nothing was written.",
            object_name(r)
        )));
    }
    if !rest.binary_files.is_empty() {
        let files: Vec<String> = rest.binary_files.iter().map(object_name).collect();
        let note = weavon::ast::join_text!(
            "The PDF has attached files that are not text, in the objects ",
            files.join(", "),
            ". The redaction does not read the content of such a file, so check each file."
        );
        messages = Some(match messages {
            Some(messages) => weavon::ast::join_text!(messages, "\n", note),
            None => note,
        });
    }
    let [SliceSource(out)] = source;
    Ok((out, messages))
}

fn without_metadata(doc: &CosDoc<'_>) -> std::result::Result<Vec<u8>, CosError> {
    let mut writer = IncrementalWriter::new(doc)?;
    match doc.trailer().get(b"Info") {
        Some(Object::Ref(r)) => writer.set_object(*r, Object::Dict(Dict::new())),
        Some(_) => {
            let r = writer.add_object(Object::Dict(Dict::new()));
            writer.set_info_ref(r);
        }
        None => {}
    }
    if let Some(Object::Ref(root)) = doc.trailer().get(b"Root")
        && let Some(mut catalog) = doc
            .get_object(*root)?
            .as_object()
            .and_then(Object::as_dict)
            .cloned()
        && let Some(metadata) = catalog.remove(b"Metadata")
    {
        if let Object::Ref(r) = metadata {
            writer.free_object(r);
        }
        let claim = StandardClaims::of(doc)?.pdfa;
        if let Some(packet) = claim.and_then(|claim| claim.packet()) {
            let mut dict = Dict::new();
            dict.insert("Type", Object::Name("Metadata".into()));
            dict.insert("Subtype", Object::Name("XML".into()));
            let r = writer.add_stream(dict, packet.into_bytes());
            catalog.insert("Metadata", Object::Ref(r));
        }
        writer.set_object(*root, Object::Dict(catalog));
    }
    let mut out = Vec::new();
    writer.write_to(&mut out)?;
    Ok(out)
}

pub(super) fn check(args: &[String]) -> Result<i32> {
    let flags = Flags::parse(args, &["--term", "--rect"])?;
    let [file] = flags.files[..] else {
        return Err(usage());
    };
    let targets = targets(&flags)?;
    let source = SliceSource(read(Path::new(file), MAX_BYTES)?);
    let report = findings(&source, &targets)
        .map_err(|e| failed(format_args!("cannot check {file} because {e}")))?;
    if let Some(lines) = report {
        let text = weavon::ast::join_text!("The file did not pass the redaction check.\n", lines);
        return Err(Error::App(text.into()));
    }
    if targets
        .iter()
        .any(|target| matches!(target, RedactTarget::Text { .. }))
    {
        crate::write_stdout(
            b"The specified terms were not found in file bytes, object strings, decoded streams or page text.\n",
        )?;
    }
    if targets
        .iter()
        .any(|target| matches!(target, RedactTarget::Region { .. }))
    {
        crate::write_stdout(
            b"No glyph, image, shading or annotation overlaps the specified page rectangles.\n",
        )?;
    }
    Ok(0)
}

pub(super) fn findings(
    source: &dyn ByteSource,
    targets: &[RedactTarget],
) -> std::result::Result<Option<String>, CosError> {
    let report = verify_redaction(source, targets, limits(false))?;
    if report.clean && report.unchecked.is_empty() {
        return Ok(None);
    }
    Ok(Some(lines_by_number(&report, targets)))
}

fn object_name(r: &ObjRef) -> String {
    weavon::ast::join_text!(r.num, " ", r.generation)
}

fn lines_by_number(report: &RedactionReport, targets: &[RedactTarget]) -> String {
    let number = |index: usize| {
        let kind = std::mem::discriminant(&targets[index]);
        targets[..=index]
            .iter()
            .filter(|target| std::mem::discriminant(*target) == kind)
            .count()
    };
    let mut lines: Vec<String> = report
        .leaks
        .iter()
        .map(|leak| {
            let n = number(leak.target);
            match leak.place {
                LeakPlace::Area { page } => {
                    weavon::ast::join_text!("Area ", n, " of page ", page, " still holds content.")
                }
                LeakPlace::PageText { page } => {
                    weavon::ast::join_text!("Term ", n, " remains in the text of page ", page, ".")
                }
                LeakPlace::Bytes { offset } => {
                    weavon::ast::join_text!("Term ", n, " remains at byte offset ", offset, ".")
                }
                LeakPlace::Object(r) => {
                    format!(
                        "Term {n} remains in a string of object {}.",
                        object_name(&r)
                    )
                }
                LeakPlace::Stream(r) => {
                    format!(
                        "Term {n} remains in the data of stream {}.",
                        object_name(&r)
                    )
                }
                _ => weavon::ast::join_text!("Term ", n, " remains in the file."),
            }
        })
        .collect();
    lines.extend(
        report
            .unchecked
            .iter()
            .map(|r| weavon::ast::join_text!("Object ", object_name(r), " could not be checked.")),
    );
    if lines.is_empty() {
        lines.push("The check did not finish.".into());
    }
    lines.join("\n")
}
