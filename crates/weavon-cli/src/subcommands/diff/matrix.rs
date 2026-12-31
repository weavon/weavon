//! `weavon diff --matrix`, the clauses of many documents side by side.

use crate::BoxError;
use crate::Result;
use crate::lists::{CollectVec as _, PushAll as _};
use weavon::ast::json::JsonWriter;
use weavon::ast::{Block, Pandoc};
use weavon::shared::words_to_inlines;
use weavon_align::matrix::{MatrixOptions, clause_matrix};
use weavon_pages::Page;
use weavon_pages::page_diff::{
    BoxDiff, BoxEdit, BoxKind, BoxSide, PageDiff, PageDiffOptions, PagePair, PageSide, page_diff,
};

use super::super::document::{
    LoadOptions, load_bytes, read_input, refuse_output_over_input, run_context,
    write_regular_output,
};
use super::{DiffFormat, render};

/// The changed pages of a PDF file against the first PDF file.
struct PageChanges<'a> {
    old: &'a str,
    new: &'a str,
    diff: PageDiff,
}

pub(super) struct Request<'a> {
    pub(super) inputs: &'a [&'a str],
    pub(super) from: Option<&'a str>,
    pub(super) format: DiffFormat,
    pub(super) standalone: bool,
    pub(super) output: Option<&'a str>,
    pub(super) sandbox: bool,
    pub(super) exit_code: bool,
}

/// Writes the matrix, and returns whether a clause or a page differs.
#[cold]
#[inline(never)]
pub(super) fn run(request: Request<'_>) -> Result<bool> {
    let options = LoadOptions {
        from: request.from,
        ..LoadOptions::default()
    };
    let mut documents = Vec::with_capacity(request.inputs.len());
    let mut first_pdf: Option<(&str, Vec<Page>)> = None;
    let mut changes = Vec::new();
    for &input in request.inputs {
        let bytes = read_input(input, request.sandbox)?;
        if request.exit_code && bytes.is_empty() {
            return Err(io_err!("The input is empty."));
        }
        refuse_output_over_input(input, request.output)?;
        let mut context = run_context(request.sandbox);
        let name = if input == "-" { "" } else { input };
        documents.push(load_bytes(&bytes, name, &options, &mut context)?.doc);
        if !bytes.starts_with(b"%PDF-") {
            continue;
        }
        let pages = weavon_pdf::extract_pdf_pages(&bytes, &context)?.try_collect_vec()?;
        match &first_pdf {
            None => first_pdf = Some((input, pages)),
            Some((old, old_pages)) => changes.push(PageChanges {
                old,
                new: input,
                diff: page_diff(old_pages, &pages, &PageDiffOptions::default()).map_err(failed)?,
            }),
        }
    }
    let named: Vec<(&str, &Pandoc)> = request.inputs.iter().copied().zip(&documents).collect_vec();
    let options = MatrixOptions {
        limits: (&run_context(request.sandbox).limits).into(),
    };
    let matrix = clause_matrix(&named, &options, &mut || true).map_err(failed)?;
    let bytes = if request.format == DiffFormat::Json {
        let matrix = matrix.to_json(None);
        let open = matrix.strip_suffix('}').unwrap_or(&matrix);
        weavon_data::concat4(open, ",\"pages\":", &pages_json(&changes), "}\n").into_bytes()
    } else {
        let mut document = Pandoc::default();
        document.blocks.push(matrix.to_table());
        document
            .blocks
            .push_all(changes.iter().flat_map(page_blocks));
        render(
            &document,
            request.format,
            request.standalone,
            run_context(request.sandbox),
        )?
    };
    write_regular_output(request.output, &bytes, "-o takes")?;
    let mut cells = matrix.rows.iter().flat_map(|row| &row.cells);
    let is_same = cells.all(|cell| cell.as_ref().is_some_and(|cell| cell.same))
        && changes.iter().all(|change| change.diff.is_unchanged());
    Ok(!is_same)
}

fn failed(error: impl std::fmt::Display) -> BoxError {
    opt_err!("weavon diff: {}", display: error)
}

#[cold]
#[inline(never)]
fn page_blocks(change: &PageChanges<'_>) -> Vec<Block> {
    let (old, new) = (change.old, change.new);
    if change.diff.is_unchanged() {
        let text = say!("The pages of {} are the same as the pages of {}.", new, old);
        return vec![Block::Para(words_to_inlines(&text))];
    }
    let changed = change.diff.pages.iter().filter(|page| !page.is_unchanged());
    let items = changed
        .map(|page| vec![Block::Plain(words_to_inlines(&page_text(page)))])
        .collect_vec();
    let text = say!("The pages of {} differ from the pages of {}:", new, old);
    vec![
        Block::Para(words_to_inlines(&text)),
        Block::BulletList(items),
    ]
}

#[cold]
#[inline(never)]
fn page_text(page: &PagePair) -> String {
    let (old, new) = match (&page.old, &page.new) {
        (Some(old), Some(new)) => (old, new),
        (Some(old), None) => return say!("Page {} is gone.", display: old.number.get()),
        (_, new) => {
            let number = new.as_ref().map_or(0, |new| new.number.get());
            return say!("Page {} is new.", display: number);
        }
    };
    let count = |is_counted: &dyn Fn(&BoxDiff) -> bool| {
        page.boxes.iter().filter(|found| is_counted(found)).count()
    };
    let counts = [
        (count(&|found| found.old.is_none()), "new"),
        (count(&|found| found.new.is_none()), "gone"),
        (count(&|found| !found.edits.is_empty()), "changed"),
    ];
    let mut parts: Vec<String> = counts
        .iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, what)| weavon_data::concat3(&weavon_data::usize_str(*count), " ", what))
        .collect_vec();
    if old.size != new.size {
        parts.push(cold!("a new page size").to_owned());
    }
    weavon_data::concat4(
        "Page ",
        &weavon_data::u64_str(u64::from(new.number.get())),
        ": ",
        &parts.join(", "),
    )
}

#[cold]
#[inline(never)]
fn pages_json(changes: &[PageChanges<'_>]) -> String {
    let mut json = JsonWriter::new();
    json.array(|out| {
        for change in changes {
            out.item(|out| {
                out.object(|out| {
                    out.field_str("old", change.old)
                        .field_str("new", change.new)
                        .field_bool("complete", change.diff.complete)
                        .field("changes", |out| {
                            out.array(|out| {
                                let pages = change.diff.pages.iter();
                                for page in pages.filter(|page| !page.is_unchanged()) {
                                    out.item(|out| write_page(out, page));
                                }
                            });
                        });
                });
            });
        }
    });
    json.into_string()
}

#[inline(never)]
fn write_page(out: &mut JsonWriter, page: &PagePair) {
    out.object(|out| {
        for (name, side) in [("old", &page.old), ("new", &page.new)] {
            out.field(name, |out| match side {
                Some(side) => write_page_side(out, side),
                None => {
                    out.null();
                }
            });
        }
        out.field("boxes", |out| {
            out.array(|out| {
                for found in &page.boxes {
                    out.item(|out| write_box(out, found));
                }
            });
        });
    });
}

fn write_page_side(out: &mut JsonWriter, side: &PageSide) {
    out.object(|out| {
        out.field_u64("page", side.number.get().into())
            .field("size_pt", |out| {
                write_numbers(out, &[side.size.0, side.size.1]);
            });
    });
}

#[inline(never)]
fn write_box(out: &mut JsonWriter, found: &BoxDiff) {
    let kind = match found.kind {
        BoxKind::Text => "text",
        BoxKind::Path => "path",
        BoxKind::Image => "image",
        _ => "annotation",
    };
    out.object(|out| {
        out.field_str("kind", kind);
        for (name, side) in [("old", &found.old), ("new", &found.new)] {
            out.field(name, |out| match side {
                Some(side) => write_box_side(out, side),
                None => {
                    out.null();
                }
            });
        }
        out.field("edits", |out| {
            out.array(|out| {
                for edit in &found.edits {
                    out.item_str(match edit {
                        BoxEdit::Moved { .. } => "moved",
                        BoxEdit::Resized { .. } => "resized",
                        BoxEdit::Content => "content",
                        _ => "style",
                    });
                }
            });
        });
    });
}

fn write_box_side(out: &mut JsonWriter, side: &BoxSide) {
    let place = side.bbox;
    out.object(|out| {
        out.field("bbox_pt", |out| {
            write_numbers(
                out,
                &[place.x0(), place.y0(), place.width(), place.height()],
            );
        })
        .field_opt_str("text", side.text.as_deref());
    });
}

fn write_numbers(out: &mut JsonWriter, numbers: &[f32]) {
    out.array(|out| {
        for &number in numbers {
            out.item_f64(number.into());
        }
    });
}
