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

/// One unordered pair, oriented by source name.
struct PageChanges<'a> {
    old: &'a str,
    new: &'a str,
    diff: PageDiff,
    coverage: weavon::comparison::Coverage,
}

pub(super) struct Request<'a> {
    pub(super) pages: bool,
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
pub(super) fn run(request: Request<'_>) -> Result<(bool, bool)> {
    let options = LoadOptions {
        from: request.from,
        ..LoadOptions::default()
    };
    let mut inputs = request.inputs.to_vec();
    if inputs.len() > 64 {
        return Err(opt_err!("Compare at most 64 documents."));
    }
    inputs.sort_unstable();
    let mut budget = weavon::comparison::Budget::default();
    let mut documents = Vec::with_capacity(inputs.len());
    let mut dates = Vec::with_capacity(inputs.len());
    let mut pdfs: Vec<(&str, Vec<Page>, weavon_pdf::ImageDigests)> = Vec::new();
    let mut duplicates = Vec::new();
    let mut changes = Vec::new();
    for &input in &inputs {
        let bytes = read_input(input, request.sandbox)?;
        if request.exit_code && bytes.is_empty() {
            return Err(io_err!("The input is empty."));
        }
        refuse_output_over_input(input, request.output)?;
        let mut context = run_context(request.sandbox);
        let name = if input == "-" { "" } else { input };
        dates.push(budget.modified(name, &bytes));
        if !request.pages {
            documents.push(load_bytes(&bytes, name, &options, &mut context)?.doc);
        }
        if bytes.starts_with(b"%PDF-") {
            if pdfs.last().is_some_and(|p| p.0 == input) {
                if duplicates.last() != Some(&(pdfs.len() - 1)) {
                    duplicates.push(pdfs.len() - 1);
                }
            } else {
                let (pages, image_digests) = weavon_pdf::extract_pdf_pages(&bytes, &context)?
                    .collect_with_image_digests(16 << 20)?;
                pdfs.push((input, pages, image_digests));
            }
        } else if request.pages {
            return Err(opt_err!("diff pages takes PDF inputs."));
        }
    }
    let count = pdfs.len();
    let pairs = (0..count)
        .flat_map(|i| (i + 1..count).map(move |j| (i, j)))
        .chain(duplicates.iter().map(|&i| (i, i)));
    let mut page_options = PageDiffOptions::default();
    page_options.max_comparisons /=
        ((count * count.saturating_sub(1)) / 2 + duplicates.len()).max(1);
    for (i, j) in pairs {
        let (old, a, a_images) = &pdfs[i];
        let (new, b, b_images) = &pdfs[j];
        let diff = page_diff(a, b, &page_options).map_err(failed)?;
        let coverage = budget.compare_with_images(a, a_images, b, b_images);
        changes.push(PageChanges {
            old,
            new,
            diff,
            coverage,
        });
    }
    let named: Vec<(&str, &Pandoc)> = inputs.iter().copied().zip(&documents).collect_vec();
    let options = MatrixOptions {
        limits: (&run_context(request.sandbox).limits).into(),
    };
    let mut matrix = if request.pages {
        None
    } else {
        Some(clause_matrix(&named, &options, &mut || true).map_err(failed)?)
    };
    let complete = matrix.as_ref().is_none_or(|m| m.complete)
        && changes
            .iter()
            .all(|p| p.diff.complete && p.coverage.complete);
    if let Some(matrix) = &mut matrix {
        matrix.complete = complete;
    }
    let bytes = if request.format == DiffFormat::Json {
        let matrix = matrix.as_ref().map_or_else(
            || format!(r#"{{"schema":"weavon-page-matrix/1","complete":{complete}}}"#),
            |m| m.to_json(None),
        );
        let open = matrix.strip_suffix('}').unwrap_or(&matrix);
        let mut versions = JsonWriter::new();
        versions.array(|out| {
            for (label, date) in inputs.iter().zip(&dates) {
                out.item(|out| {
                    out.object(|out| {
                        out.field_str("source", label);
                        if let Some(date) = date {
                            out.field_str("modified", date);
                        } else {
                            out.field_null("modified");
                        }
                    });
                });
            }
        });
        format!(
            "{open},\"versions\":{},\"pages\":{}}}\n",
            versions.into_string(),
            pages_json(&changes)
        )
        .into_bytes()
    } else {
        let mut document = Pandoc::default();
        if let Some(matrix) = &matrix {
            document.blocks.push(matrix.to_table());
        }
        for (name, date) in inputs.iter().zip(&dates) {
            let date = date.as_deref().unwrap_or("unknown");
            document.blocks.push(Block::Para(words_to_inlines(&format!(
                "{name} modified {date}"
            ))));
        }
        if !complete {
            document
                .blocks
                .push(Block::Para(words_to_inlines("Comparison incomplete.")));
        }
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
    let mut cells = matrix
        .iter()
        .flat_map(|m| &m.rows)
        .flat_map(|row| &row.cells);
    let is_same = cells.all(|cell| cell.as_ref().is_some_and(|cell| cell.same))
        && changes.iter().all(|change| {
            change.diff.is_unchanged()
                && change.coverage.unmatched == 0
                && change.coverage.moved == 0
                && change.coverage.visibility == 0
        });
    Ok((!is_same, complete))
}

fn failed(error: impl std::fmt::Display) -> BoxError {
    opt_err!("weavon diff: {}", display: error)
}

#[cold]
#[inline(never)]
fn page_blocks(change: &PageChanges<'_>) -> Vec<Block> {
    let (old, new) = (change.old, change.new);
    let coverage_changed = change.coverage.unmatched > 0
        || change.coverage.moved > 0
        || change.coverage.visibility > 0;
    let complete = change.diff.complete && change.coverage.complete;
    if change.diff.is_unchanged() && !coverage_changed {
        let text = if complete {
            say!("The pages of {} are the same as the pages of {}.", new, old)
        } else {
            say!(
                "The pages of {} and {} could not be compared completely.",
                new,
                old
            )
        };
        return vec![Block::Para(words_to_inlines(&text))];
    }
    let changed = change.diff.pages.iter().filter(|page| !page.is_unchanged());
    let mut items: Vec<Vec<Block>> = changed
        .map(|page| vec![Block::Plain(words_to_inlines(&page_text(page)))])
        .collect_vec();
    if coverage_changed && items.is_empty() {
        let mut details = Vec::new();
        if change.coverage.unmatched > 0 {
            details.push(format!("{} unmatched", change.coverage.unmatched));
        }
        if change.coverage.moved > 0 {
            details.push(format!("{} moved", change.coverage.moved));
        }
        if change.coverage.visibility > 0 {
            details.push(format!("{} visibility", change.coverage.visibility));
        }
        items.push(vec![Block::Plain(words_to_inlines(&format!(
            "Visual content differs: {}",
            details.join(", ")
        )))]);
    }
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
        (Some(old), None) => {
            return say!("Only the first file contains page {}.", display: old.number.get());
        }
        (_, new) => {
            let number = new.as_ref().map_or(0, |new| new.number.get());
            return say!("Only the second file contains page {}.", display: number);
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
        .map(|(count, what)| format!("{count} {what}"))
        .collect_vec();
    if old.size != new.size {
        parts.push("a new page size".to_owned());
    }
    format!("Page {}: {}", new.number.get(), parts.join(", "))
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
                        .field_bool("complete", change.diff.complete && change.coverage.complete)
                        .field_u64("text_runs", change.coverage.runs)
                        .field_u64("vector_paths", change.coverage.paths)
                        .field_u64("clipped_runs", change.coverage.clipped)
                        .field_u64("unmatched", change.coverage.unmatched)
                        .field_u64("moved", change.coverage.moved)
                        .field_u64("visibility", change.coverage.visibility)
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
