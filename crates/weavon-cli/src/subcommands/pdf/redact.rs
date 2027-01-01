use crate::BoxError;
use crate::Result;
use crate::lists::CollectVec as _;
use std::path::Path;

use weavon::MediaBag;
use weavon::ast::{Block, Inline, Pandoc};
use weavon::byte_source::{ByteSource, SliceSource};
use weavon::redact::{RedactOptions as Rule, RedactOutcome, redact_document_with_tokens};
use weavon_cos::{
    CosDoc, CosError, LeakPlace, ObjRef, Rect, RedactOptions, RedactTarget, RedactionReport,
    redact_pdf, remaining_text, verify_redaction,
};

use super::edit::{failed, limits};
use super::flags::{Flags, usage};
use super::{MAX_BYTES, claims};
use crate::subcommands::document::note;
use crate::subcommands::publish::read;

#[inline(never)]
pub(super) fn targets(flags: &Flags<'_>) -> Result<Vec<RedactTarget>> {
    let mut targets: Vec<RedactTarget> = flags
        .all("--term")
        .map(|text| RedactTarget::Text {
            text: text.into(),
            ignore_case: true,
        })
        .collect_vec();
    for rect in flags.all("--rect") {
        targets.push(
            region(rect).ok_or_else(|| {
                opt_err!("Give --rect as PAGE:LEFT,BOTTOM,RIGHT,TOP, not {}.", rect)
            })?,
        );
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

fn damaged(error: CosError) -> BoxError {
    match error {
        CosError::Malformed { .. } => failed(say!(
            "{}. Run weavon pdf repair FILE -o FIXED.pdf, then redact FIXED.pdf",
            display: error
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
        .collect_vec()
}

#[inline(never)]
pub(crate) fn add_hidden_matches(
    input: &[u8],
    rule: &Rule,
    outcome: &mut RedactOutcome,
) -> Result<Vec<usize>> {
    let source = SliceSource(input);
    let doc = CosDoc::open(&source, limits(false)).map_err(damaged)?;
    let known = text_targets(&outcome.redacted_tokens, rule.case_insensitive);
    let texts = remaining_text(&doc, &known).map_err(failed)?.texts;
    let block = |text: String| Block::Plain(vec![Inline::Str(text.into())]);
    let mut hidden = Pandoc {
        blocks: texts.into_iter().map(block).collect_vec(),
        ..Pandoc::default()
    };
    let found = redact_document_with_tokens(&mut hidden, &mut MediaBag::default(), rule)?;
    outcome.redacted_tokens.extend(found.redacted_tokens);
    for (name, count) in found.report.counts {
        *outcome.report.counts.entry(name).or_default() += count;
    }
    let terms = text_targets(&rule.terms, rule.case_insensitive);
    weavon::pdf_tools::unmatched_terms(&doc, &terms)
}

#[inline(never)]
pub(crate) fn redact_in_place(
    input: Vec<u8>,
    terms: &[String],
    ignore_case: bool,
    scrub_metadata: bool,
) -> Result<(Vec<u8>, Option<String>)> {
    let source = SliceSource(input);
    let doc = CosDoc::open(&source, limits(false)).map_err(damaged)?;
    let targets = text_targets(terms, ignore_case);
    let mut out = Vec::new();
    let mut options = RedactOptions::default();
    options.image_metadata = true;
    options.strip_metadata = scrub_metadata;
    let stats = redact_pdf(&doc, &targets, &options, &mut out).map_err(failed)?;
    if stats.unchecked != 0 {
        return Err(failed(cold!(
            "The redaction could not read or change a stream of the PDF, so a match can remain in the file. Nothing was written."
        )));
    }
    let mut messages = claims::settle(&mut out)?;
    let source = [SliceSource(out)];
    let new = CosDoc::open(&source[0], limits(false)).map_err(failed)?;
    let rest = remaining_text(&new, &targets).map_err(failed)?;
    if rest.holds_target {
        return Err(failed(cold!(
            "A match remains in the PDF after the redaction. Nothing was written."
        )));
    }
    if let Some(r) = rest.unchecked.first() {
        return Err(failed(say!(
            "The redaction could not read object {} of the new PDF, so a match can remain in the file. Nothing was written.",
            object_name(r)
        )));
    }
    if !rest.binary_files.is_empty() {
        let files: Vec<String> = rest.binary_files.iter().map(object_name).collect_vec();
        let note = say!(
            "The PDF has attached files that are not text, in the objects {}. The redaction does not read the content of such a file, so check each file.",
            files.join(", ")
        );
        messages = Some(match messages {
            Some(messages) => weavon::ast::join_text!(messages, "\n", note),
            None => note,
        });
    }
    let [SliceSource(out)] = source;
    Ok((out, messages))
}

#[inline(never)]
pub(super) fn check(args: &[String], json: bool) -> Result<i32> {
    let flags = Flags::parse(args, "verify-redaction")?;
    let [file] = flags.files[..] else {
        return Err(usage());
    };
    let targets = targets(&flags)?;
    let source = SliceSource(read(Path::new(file), MAX_BYTES)?);
    let report = verify_redaction(&source, &targets, limits(false))
        .map_err(|e| failed(say!("cannot check {} because {}", display: file, e)))?;
    let has_text = targets
        .iter()
        .any(|target| matches!(target, RedactTarget::Text { .. }));
    if json {
        return check_json(&report, &targets, has_text);
    }
    if !report.clean {
        let lines = lines_by_number(&report, &targets);
        let text = say!("The file did not pass the redaction check.\n{}", lines);
        return Err(crate::app_err(&text));
    }
    if has_text {
        crate::write_output(
            cold!(
                "The specified terms were not found in file bytes, object strings, decoded streams or page text.\n"
            )
            .as_bytes(),
        )?;
        if report.shows_text {
            note(cold!(
                "Warning: The space of a removed text can keep its width. The width can show which text it was."
            ));
        }
        if report.draws_images {
            note(cold!(
                "Warning: The check does not read text in the pixels of an image."
            ));
        }
    }
    if targets
        .iter()
        .any(|target| matches!(target, RedactTarget::Region { .. }))
    {
        crate::write_output(
            b"No glyph, image, shading or annotation overlaps the specified page rectangles.\n",
        )?;
    }
    Ok(0)
}

#[cold]
#[inline(never)]
fn check_json(report: &RedactionReport, targets: &[RedactTarget], has_text: bool) -> Result<i32> {
    let mut w = weavon::ast::json::JsonWriter::new();
    w.object(|w| {
        w.field_str("schema", "weavon.verify.redaction")
            .field_str("schema_version", "1.0")
            .field_bool("passed", report.clean)
            .field_str("status", if report.clean { "clean" } else { "failed" })
            .field("leaks", |w| {
                w.array(|w| {
                    for leak in &report.leaks {
                        w.item(|w| {
                            w.object(|w| write_leak_json(w, leak, targets));
                        });
                    }
                });
            })
            .field("unchecked", |w| {
                w.array(|w| {
                    for r in &report.unchecked {
                        w.item_str(&object_name(r));
                    }
                });
            })
            .field("warnings", |w| {
                w.array(|w| {
                    if has_text && report.shows_text {
                        w.item_str(cold!(
                            "The space of a removed text can keep its width. The width can show which text it was."
                        ));
                    }
                    if has_text && report.draws_images {
                        w.item_str(cold!(
                            "The check does not read text in the pixels of an image."
                        ));
                    }
                });
            });
    });
    crate::write_output(weavon_data::concat2(&w.into_string(), "\n").as_bytes())?;
    Ok(i32::from(!report.clean))
}

#[inline(never)]
fn target_number(targets: &[RedactTarget], index: usize) -> usize {
    let kind = std::mem::discriminant(&targets[index]);
    targets[..=index]
        .iter()
        .filter(|target| std::mem::discriminant(*target) == kind)
        .count()
}

#[inline(never)]
fn leak_message(leak: &weavon_cos::RedactionLeak, targets: &[RedactTarget]) -> String {
    let n = target_number(targets, leak.target);
    match leak.place {
        LeakPlace::Area { page } => {
            say!("Area {} of page {} still holds content.", display: n, page)
        }
        LeakPlace::PageText { page } => {
            say!("Term {} remains in the text of page {}.", display: n, page)
        }
        LeakPlace::Bytes { offset } => {
            say!("Term {} remains at byte offset {}.", display: n, offset)
        }
        LeakPlace::Object(r) => {
            say!(
                "Term {} remains in a string of object {}.",
                display: n,
                object_name(&r)
            )
        }
        LeakPlace::Stream(r) => {
            say!(
                "Term {} remains in the data of stream {}.",
                display: n,
                object_name(&r)
            )
        }
        _ => say!("Term {} remains in the file.", display: n),
    }
}

#[cold]
#[inline(never)]
fn write_leak_json(
    w: &mut weavon::ast::json::JsonWriter,
    leak: &weavon_cos::RedactionLeak,
    targets: &[RedactTarget],
) {
    let n = target_number(targets, leak.target);
    let kind = match leak.place {
        LeakPlace::Area { .. } => "area",
        LeakPlace::PageText { .. } => "page_text",
        LeakPlace::Bytes { .. } => "bytes",
        LeakPlace::Object(_) => "object",
        LeakPlace::Stream(_) => "stream",
        _ => "file",
    };
    w.field_str("kind", kind).field_usize("target", n);
    match leak.place {
        LeakPlace::Area { page } | LeakPlace::PageText { page } => {
            w.field_usize("page", page);
        }
        LeakPlace::Bytes { offset } => {
            w.field_u64("offset", offset);
        }
        LeakPlace::Object(r) | LeakPlace::Stream(r) => {
            w.field_str("object", &object_name(&r));
        }
        _ => {}
    }
    w.field_str("message", &leak_message(leak, targets));
}

#[inline(never)]
pub(super) fn findings(
    source: &dyn ByteSource,
    targets: &[RedactTarget],
) -> std::result::Result<Option<String>, CosError> {
    let report = verify_redaction(source, targets, limits(false))?;
    Ok((!report.clean).then(|| lines_by_number(&report, targets)))
}

fn object_name(r: &ObjRef) -> String {
    weavon::ast::join_text!(r.num, " ", r.generation)
}

#[inline(never)]
fn lines_by_number(report: &RedactionReport, targets: &[RedactTarget]) -> String {
    let mut lines: Vec<String> = report
        .leaks
        .iter()
        .map(|leak| leak_message(leak, targets))
        .collect_vec();
    lines.extend(
        report
            .unchecked
            .iter()
            .map(|r| say!("Object {} could not be checked.", object_name(r))),
    );
    if lines.is_empty() {
        lines.push(cold!("The check did not finish.").into());
    }
    lines.join("\n")
}
