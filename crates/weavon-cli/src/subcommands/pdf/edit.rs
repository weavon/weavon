use std::path::Path;

use weavon::{Error, Result, byte_source::SliceSource, shared::sha256_hex};
use weavon_cos::{
    CosDoc, CosError, CosLimits, FillOptions, InfoKey, OptimizeOptions, PageRange, Placement, Rect,
    RedactOptions, RedactTarget, Rotation, Stamp, StampContent, StampFont, TextStamp, Turn,
    crop_pages, drawn_text, extract_pages, fill_form, merge_documents, optimize_pdf, redact_pdf,
    reorder_pages, repair_document, rotate_pages, set_info, stamp_pages,
};

use super::MAX_BYTES;
use super::flags::{Flags, bad, usage};
use super::forms::{self, Setting};
use super::{claims, redact};
use crate::subcommands::document::note;
use crate::subcommands::publish::{Destination, Wording, read};

pub(super) enum Edit<'a> {
    Rotate(PageRange, Rotation),
    Crop(PageRange, Rect),
    Info(InfoKey, &'a str),
    Extract(PageRange),
    Reorder(PageRange),
    Merge,
    Repair,
    Fill { values: Vec<Setting>, flatten: bool },
    Stamp(PageRange, Box<Stamp>),
    Optimize,
    Redact(Vec<RedactTarget>),
}

const WORDING: Wording = Wording {
    error: failed,
    not_saved: "The edited PDF did not pass verification because the saved file is not the same as the edit.",
    undo_not_saved: "The edited PDF did not pass verification because the undo copy is not the same as the input.",
    input_changed: "The source changed before replacement.",
    #[cfg(unix)]
    sync_error_names_folder: true,
};

struct Job<'a> {
    op: Edit<'a>,
    files: Vec<&'a str>,
    dest: Destination<'a>,
    expected: Option<&'a str>,
}

fn sentence(text: impl std::fmt::Display) -> String {
    let text = text.to_string();
    let mut chars = text.chars();
    let head: String = chars
        .next()
        .into_iter()
        .flat_map(char::to_uppercase)
        .collect();
    let stop = if text.ends_with('.') { "" } else { "." };
    format!("{head}{}{stop}", chars.as_str())
}

pub(super) fn failed(error: impl std::fmt::Display) -> Error {
    Error::App(sentence(error).into())
}

fn font_advice(problem: impl std::fmt::Display) -> Error {
    failed(format_args!(
        "{problem}. Install the font pack of its script with `weavon setup --fonts`, or a system font that has it"
    ))
}

pub(super) fn unopened(file: &str, error: CosError) -> Error {
    failed(format_args!("cannot open {file} because {error}"))
}

fn page_list(list: &str) -> Result<PageRange> {
    list.parse().map_err(|e| Error::Option(sentence(e).into()))
}

pub(super) fn invalid(reason: &str) -> Error {
    failed(weavon::ast::join_text!(
        "The edited PDF did not pass verification because ",
        reason,
        "."
    ))
}

fn with_damage(op: &Edit<'_>, source: &SliceSource<Vec<u8>>, error: Error) -> Error {
    if matches!(op, Edit::Repair)
        && let Err(damage) = CosDoc::open(source, limits(false))
    {
        return failed(format_args!(
            "{error}\nThe input is damaged because {damage}"
        ));
    }
    error
}

fn allowed(command: &str) -> &'static [&'static str] {
    weavon::ast::match_name! { command,
        "rotate" | "crop" => &["--output", "--expect-sha256", "--in-place", "--pages"],
        "fill" => &[
            "--output",
            "--expect-sha256",
            "--in-place",
            "--set",
            "--data",
            "--flatten",
        ],
        "stamp" => &[
            "--output",
            "--expect-sha256",
            "--in-place",
            "--text",
            "--pages",
            "--position",
            "--opacity",
            "--size",
        ],
        "redact" => &[
            "--output",
            "--expect-sha256",
            "--in-place",
            "--term",
            "--rect",
        ],
        _ => &["--output", "--expect-sha256", "--in-place"],
    }
}

fn parse(args: &[String]) -> Result<Job<'_>> {
    let (command, rest) = args.split_first().ok_or_else(usage)?;
    let flags = Flags::parse(rest, allowed(command))?;
    let files = &flags.files;
    let &file = files.first().ok_or_else(usage)?;
    let expected = flags.one("--expect-sha256");
    let dest = match (flags.on("--in-place"), flags.one("--output"), expected) {
        (true, None, Some(hash)) => Destination::Replace(hash),
        (true, _, _) => {
            return Err(Error::Option(
                "Use --in-place with --expect-sha256 and without -o.".into(),
            ));
        }
        (false, Some(out), _) => Destination::Copy(out.into()),
        (false, None, _) => Destination::Copy(Path::new(file).with_extension("edited.pdf")),
    };
    let pages = match flags.one("--pages") {
        Some(list) => page_list(list)?,
        None => PageRange::all(),
    };
    let op = match (command.as_str(), &files[1..]) {
        ("rotate", [degrees]) => {
            let rotation = degrees
                .parse()
                .ok()
                .and_then(Rotation::from_degrees)
                .ok_or_else(|| bad(format_args!("The angle {degrees} is not a multiple of 90.")))?;
            Edit::Rotate(pages, rotation)
        }
        ("crop", [x1, y1, x2, y2]) => {
            let (left, bottom) = (number(x1)?, number(y1)?);
            let (right, top) = (number(x2)?, number(y2)?);
            let rect = Rect::new(left, bottom, right, top)
                .filter(|_| left < right && bottom < top)
                .ok_or_else(|| {
                    bad(format_args!(
                        "The crop box {x1} {y1} {x2} {y2} has no area. LEFT must be less than RIGHT, and BOTTOM must be less than TOP."
                    ))
                })?;
            Edit::Crop(pages, rect)
        }
        ("set-info", [key, text]) => {
            let field = [
                InfoKey::Title,
                InfoKey::Author,
                InfoKey::Subject,
                InfoKey::Keywords,
                InfoKey::Creator,
                InfoKey::Producer,
            ]
            .into_iter()
            .find(|k| k.name().eq_ignore_ascii_case(key))
            .ok_or_else(|| {
                bad(format_args!(
                    "{key} is not an information key. Use Title, Author, Subject, Keywords, Creator or Producer."
                ))
            })?;
            Edit::Info(field, text)
        }
        ("extract", [list]) => Edit::Extract(page_list(list)?),
        ("reorder", [list]) => Edit::Reorder(page_list(list)?),
        ("merge", [_, ..]) => Edit::Merge,
        ("repair", []) => Edit::Repair,
        ("fill", []) => Edit::Fill {
            values: forms::settings(&flags)?,
            flatten: flags.on("--flatten"),
        },
        ("stamp", []) => Edit::Stamp(pages, Box::new(stamp(&flags)?)),
        ("optimize", []) => Edit::Optimize,
        ("redact", []) => Edit::Redact(redact::targets(&flags)?),
        _ => return Err(usage()),
    };
    let files = match op {
        Edit::Merge => flags.files,
        _ => vec![file],
    };
    Ok(Job {
        op,
        files,
        dest,
        expected,
    })
}

fn number(text: &str) -> Result<f64> {
    text.parse()
        .ok()
        .filter(|value: &f64| value.is_finite())
        .ok_or_else(|| bad(format_args!("{text} is not a number.")))
}

fn stamp(flags: &Flags<'_>) -> Result<Stamp> {
    let text = flags.one("--text").ok_or_else(usage)?;
    let placement = match flags.one("--position").unwrap_or("center") {
        "center" => Placement::Center,
        "diagonal" => Placement::Diagonal,
        "header" => Placement::Header,
        "footer" => Placement::Footer,
        place => {
            let (x, y) = place.split_once(',').ok_or_else(usage)?;
            Placement::At {
                x: number(x)?,
                y: number(y)?,
            }
        }
    };
    let size = match flags.one("--size") {
        Some(size) => number(size)?,
        None if matches!(placement, Placement::Center | Placement::Diagonal) => 48.0,
        None => 12.0,
    };
    let font = super::font::covering(text)?.ok_or_else(|| {
        font_advice("no installed font has a glyph for each character of the stamp text")
    })?;
    let font = StampFont::Embedded(font);
    let content = TextStamp::new(text, font, size);
    let mut stamp = Stamp::new(StampContent::Text(content));
    stamp.placement = placement;
    if let Some(opacity) = flags.one("--opacity") {
        stamp.opacity = number(opacity)?;
    }
    Ok(stamp)
}

pub(super) fn limits(repair: bool) -> CosLimits {
    CosLimits {
        max_repair_len: if repair { MAX_BYTES as u64 } else { 0 },
        max_output_len: MAX_BYTES as u64,
        ..CosLimits::default()
    }
}

pub(super) fn run(args: &[String]) -> Result<i32> {
    let job = parse(args)?;
    let mut sources = Vec::new();
    let mut remaining = MAX_BYTES;
    for &file in &job.files {
        let bytes = read(Path::new(file), remaining)?;
        if sources.is_empty()
            && job
                .expected
                .is_some_and(|hash| !sha256_hex(&bytes).eq_ignore_ascii_case(hash))
        {
            return Err(failed("The SHA-256 digest does not match the file."));
        }
        remaining -= bytes.len();
        sources.push(SliceSource(bytes));
    }
    let docs = job
        .files
        .iter()
        .zip(&sources)
        .map(|(file, s)| {
            CosDoc::open(s, limits(matches!(job.op, Edit::Repair))).map_err(|e| unopened(file, e))
        })
        .collect::<Result<Vec<_>>>()?;
    let mut bytes = Vec::new();
    let explain = |error| with_damage(&job.op, &sources[0], error);
    write(&job.op, &docs, &mut bytes).map_err(explain)?;
    let broken_claims = match job.op {
        Edit::Rotate(..) | Edit::Crop(..) | Edit::Info(..) | Edit::Repair | Edit::Optimize => None,
        _ => claims::settle(&sources, &mut bytes)?,
    };
    let added_revisions = 1 + usize::from(broken_claims.is_some());
    let input = Path::new(job.files[0]);
    let undo = WORDING.publish(input, &sources[0].0, bytes.into(), &job.dest, &|saved| {
        let result = SliceSource(saved);
        let output = CosDoc::open(&result, limits(false)).map_err(|e| explain(failed(e)))?;
        super::verify::verify(
            &job.op,
            &docs,
            &output,
            &sources,
            &result.0,
            added_revisions,
        )
        .map_err(explain)?;
        for (file, source) in job.files.iter().zip(&sources) {
            if read(Path::new(file), source.0.len())? != source.0 {
                return Err(failed("An input file changed during the edit."));
            }
        }
        Ok(())
    })?;
    if let Some(messages) = broken_claims {
        note(&messages);
    }
    if let (Some(undo), Edit::Redact(_)) = (undo, &job.op) {
        note(&weavon::ast::join_text!(
            "The undo copy ",
            undo.display(),
            " keeps the removed text."
        ));
    }
    Ok(0)
}

fn write(op: &Edit<'_>, docs: &[CosDoc<'_>], out: &mut Vec<u8>) -> Result<()> {
    let doc = &docs[0];
    match op {
        Edit::Rotate(range, rotation) => rotate_pages(doc, range, Turn::To(*rotation), out),
        Edit::Crop(range, rect) => crop_pages(doc, range, *rect, out),
        Edit::Info(key, text) => set_info(doc, &[(*key, Some(text))], out),
        Edit::Extract(range) => extract_pages(doc, range, out),
        Edit::Reorder(range) => reorder_pages(doc, range, out),
        Edit::Merge => merge_documents(&docs.iter().collect::<Vec<_>>(), &limits(false), out),
        Edit::Repair => repair_document(doc, out),
        Edit::Fill { values, flatten } => {
            let values = forms::resolve(doc, values)?;
            let mut options = if *flatten {
                FillOptions::flatten()
            } else {
                FillOptions::default()
            };
            let text = drawn_text(doc, &values).map_err(failed)?;
            let font = super::font::covering(&text)?;
            let no_font = font.is_none();
            if let Some(font) = font {
                options = options.with_font(font);
            }
            let filled = fill_form(doc, &values, &options, out);
            if no_font && let Err(error @ CosError::Field { .. }) = &filled {
                return Err(font_advice(error));
            }
            filled
        }
        Edit::Stamp(range, stamp) => stamp_pages(doc, range, stamp, out),
        Edit::Optimize => optimize_pdf(doc, &OptimizeOptions::default(), out).map(|_| ()),
        Edit::Redact(targets) => {
            let stats = redact_pdf(doc, targets, &RedactOptions::default(), out).map_err(failed)?;
            if stats.unchecked != 0 {
                let streams = match stats.unchecked {
                    1 => "1 stream".to_owned(),
                    n => weavon::ast::join_text!(n, " streams"),
                };
                return Err(failed(weavon::ast::join_text!(
                    "The redaction could not read or change ",
                    streams,
                    ", so a term can remain in the file. Nothing was written."
                )));
            }
            Ok(())
        }
    }
    .map_err(failed)
}
