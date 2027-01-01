//! `weavon git-setup --merge`, the command that Git runs to merge a Word file
//! that both branches changed.

use crate::Result;
use crate::lists::{CollectVec as _, PushAll as _};
use std::collections::HashSet;
use std::fmt::Display;

use weavon::ast::align::{Budget, Edit, SearchLimits, myers};
use weavon::ast::diff::{DELETION_CLASS, INSERTION_CLASS};
use weavon::ast::walk::{VisitorMut, query_blocks, walk_mut};
use weavon::ast::{Attr, Block, Inline, ListAttributes, MetaValue, OrderedMap, Pandoc, Row, Text};
use weavon::shared::{archive_timestamp, stringify_blocks, stringify_meta};
use weavon::{
    CompatMode, Error, Extension, Extensions, MediaBag, OfficeShadow, WriterOptions,
    default_extensions, formats,
};
use weavon_align::merge3::{Conflict, ConflictKind, MergeOptions, merge};
use weavon_docx::edit::Attribution;

use super::super::diff::MediaNames;
use super::super::document::{native_context, note, read_bytes, run_context, write_regular_output};
use super::super::excerpt;
use comments::Settled;
use source::{Side, Unseen};

mod comments;
mod source;

const LISTED: usize = 20;

pub(super) trait SamePair {
    fn same(&self, old: usize, new: usize) -> bool;
}

impl<F: Fn(usize, usize) -> bool> SamePair for F {
    fn same(&self, old: usize, new: usize) -> bool {
        self(old, new)
    }
}

#[inline(never)]
fn shortest_edits(
    old_len: usize,
    new_len: usize,
    limits: SearchLimits,
    same: &dyn SamePair,
) -> Option<Vec<Edit>> {
    let mut go = || true;
    let mut budget = Budget::new(limits.max_work, &mut go);
    myers(old_len, new_len, limits, &mut budget, |x, y| {
        same.same(x, y)
    })
}

#[cold]
#[inline(never)]
pub(super) fn run(files: &[&str]) -> Result<i32> {
    let [base, ours, theirs, path] = files else {
        return Err(opt_err!(
            "weavon git-setup: --merge needs BASE OURS THEIRS PATH."
        ));
    };
    if !path.to_ascii_lowercase().ends_with(".docx") {
        return Err(opt_err!("weavon git-setup: --merge needs a .docx file."));
    }
    merge_files(base, ours, theirs, path)
        .inspect_err(|_| note(&say!("{}: no merge. The file of ours stays.", path)))
}

#[cold]
#[inline(never)]
fn merge_files(base: &str, ours: &str, theirs: &str, path: &str) -> Result<i32> {
    let read = |file: &str| read_bytes(Some(file), &mut native_context());
    let base = read(base)?;
    let mut media = MediaNames::new(false);
    let mut file = Side::read(read(ours)?, &mut media)?;
    let mut their_side = Side::read(read(theirs)?, &mut media)?;
    // Git gives an empty base when both branches add the file.
    let mut base_side = if base.is_empty() {
        None
    } else {
        Some(Side::read(base, &mut media)?)
    };
    let unseen = [base_side.as_ref().unwrap_or(&file), &file, &their_side].map(Side::unseen);
    let both_changed_comment = comments::align(base_side.as_mut(), &file, &mut their_side);
    let (base, base_comments) =
        base_side.map_or_else(Default::default, |side| (side.doc, side.comments));
    let mut comments = comments::merge(&base_comments, &file.comments, &their_side.comments);
    let options = MergeOptions {
        limits: (&native_context().limits).into(),
    };
    let error = |error: &dyn Display| opt_err!("weavon git-setup: {}", display: error);
    let mut merged =
        merge(&base, &file.doc, &their_side.doc, &options, &mut || true).map_err(|e| error(&e))?;
    let mut written_again = Vec::new();
    let mut right_numbers = true;
    let mut kept_value = false;
    if merged.document != file.doc
        || comments::has_change(&merged.document, &comments, &file.comments)
    {
        let by = Attribution::at_unix_time("theirs", archive_timestamp(&mut native_context()))
            .map_err(|e| error(&e))?;
        kept_value = keep_ours(&mut merged.document.meta.0);
        let mut track = TrackConflicts::new(&by);
        walk_mut(&mut merged.document, &mut track);
        let comment_conflicts = track.comment_conflicts;
        let is_open =
            |conflict: &Conflict| !comment_conflicts.contains(&conflict.number.to_string());
        merged.conflicts.retain(is_open);
        comments::separate(&mut merged.document, &mut comments);
        comments::drop_deleted(&merged.document, &mut comments);
        let our_comments: HashSet<_> = file.comments.keys().cloned().collect();
        file = file.with_texts(&merged.document, Some(&comments), &by, &mut media)?;
        comments::use_ids_of(&mut merged.document, &mut comments, &our_comments, &file);
        if file.doc != merged.document
            || comments::has_change(&merged.document, &comments, &file.comments)
        {
            // A title paragraph becomes metadata, so it has no source.
            let fields = merged.document.meta.0.iter();
            let paragraphs = fields.filter(|(key, _)| key.as_str() != "references");
            written_again.push_all(paragraphs.map(|(_, value)| stringify_meta(value)));
            let blocks = merged.document.blocks.iter();
            let texts: Vec<_> = blocks
                .map(|b| stringify_blocks(std::slice::from_ref(b)))
                .collect_vec();
            let doc = &mut merged.document;
            let (source, missing) =
                source::of_merge(doc, &comments, &file, their_side, &by, &mut media)?;
            written_again.push_all(missing.iter().filter_map(|at| texts.get(*at).cloned()));
            let bytes = write_docx(&mut merged.document, source, &missing, media.bag)?;
            file = Side::read(bytes, &mut MediaNames::new(false))?;
            right_numbers = list_numbers(&file.doc) == list_numbers(&merged.document);
        }
        write_regular_output(
            Some(ours),
            &file.bytes,
            cold!("weavon git-setup: --merge needs"),
        )?;
    }
    let mut missing = Unseen::missing(&unseen, &file.unseen());
    if !missing.contains(&source::COMMENTS)
        && !comments::are_those_of(&merged.document, &comments, &file)
    {
        missing.push(source::COMMENTS);
    }
    let mut message = if merged.is_clean() {
        cold!("merged. A change of theirs that changes only a format, for example a color, is not in the file.").to_owned()
    } else {
        conflict_text(&merged.conflicts)
    };
    if kept_value {
        message.push_str(cold!("\n  A conflict in a value that is not text, for example a list of authors, has no change to accept. The file keeps the value of ours."));
    }
    let mut checks = Vec::new();
    if !written_again.is_empty() || !right_numbers {
        checks.push(cold!("Check the format and the list numbers of the file.").to_owned());
    }
    if both_changed_comment {
        checks.push(cold!("Both sides changed a comment. The file has both texts.").to_owned());
    }
    for part in missing {
        checks.push(say!("Compare {} with the file of theirs.", part));
    }
    for check in &checks {
        weavon_data::push_slices(&mut message, &["\n  ", check]);
    }
    if !checks.is_empty() {
        message.push_str(cold!("\n  Then use git add."));
    }
    if !written_again.is_empty() {
        message.push_str(cold!("\n  Weavon wrote these parts again."));
        let texts = written_again.iter();
        let line = |text: &Text| match text.trim() {
            "" => cold!("A part with no text.").to_owned(),
            text => weavon_data::concat3("\"", &excerpt(text), "\""),
        };
        push_lines(&mut message, texts.map(line));
    }
    note(&say!("{}: {}", display: path, message));
    Ok(i32::from(!merged.is_clean() || !checks.is_empty()))
}

fn push_lines(text: &mut String, lines: impl ExactSizeIterator<Item = String>) {
    let more = lines.len().checked_sub(LISTED);
    for line in lines.take(LISTED) {
        weavon_data::push_slices(text, &["\n  ", &line]);
    }
    if let Some(more @ 1..) = more {
        text.push_str(&say!("\n  {} more.", display: more));
    }
}

#[cold]
#[inline(never)]
fn write_docx(
    merged: &mut Pandoc,
    source: OfficeShadow,
    missing: &[usize],
    media: MediaBag,
) -> Result<Vec<u8>> {
    for at in missing {
        // Word gives a paragraph with no style the style Normal, and the
        // writer gives it a different one.
        if let Some(block @ Block::Para(_)) = merged.blocks.get_mut(*at) {
            let style = ("custom-style".into(), "Normal".into());
            let paragraph = std::mem::replace(block, Block::HorizontalRule);
            *block = Block::div(Attr::new("", Vec::new(), vec![style]), vec![paragraph]);
        }
    }
    let mut context = run_context(true);
    context.media = media;
    context.set_office_shadow(Some(source));
    let mut options = WriterOptions::default();
    options.extensions = docx_extensions();
    options.native_features = true;
    let writer = formats::writer_with_mode("docx", CompatMode::Native)
        .ok_or_else(|| Error::UnknownWriter("docx".into()))?;
    Ok(writer.write(merged, &options, &mut context)?.into_bytes())
}

#[inline(never)]
fn list_numbers(doc: &Pandoc) -> Vec<ListAttributes> {
    let mut numbers = Vec::new();
    query_blocks(doc, |block| {
        if let Block::OrderedList(list) = block {
            numbers.push(list.0);
        }
    });
    numbers
}

fn docx_extensions() -> Extensions {
    let mut extensions = default_extensions("docx");
    extensions.enable(Extension::Styles);
    extensions.enable(Extension::EmptyParagraphs);
    extensions
}

#[cold]
#[inline(never)]
fn conflict_text(conflicts: &[Conflict]) -> String {
    let count = match conflicts.len() {
        1 => "1 conflict".to_owned(),
        count => say!("{} conflicts", display: count),
    };
    let mut text = say!(
        "{}. In Word, reject the changes of a conflict to keep ours, or accept them to take theirs.",
        count
    );
    let lines = conflicts.iter().map(|conflict| {
        if conflict.kind == ConflictKind::MoveMove {
            return say!("Both moved \"{}\".", excerpt(&conflict.base));
        }
        let [ours, theirs] = [&conflict.ours, &conflict.theirs].map(|text| match text.as_str() {
            "" => "has no text".to_owned(),
            text => weavon_data::concat3("\"", &excerpt(text), "\""),
        });
        say!("Ours {}, theirs {}.", ours, theirs)
    });
    push_lines(&mut text, lines);
    text
}

/// A Word file cannot show both sides of a value that is not text, so the
/// value of ours stays. Returns `true` when there is such a value.
#[inline(never)]
fn keep_ours(fields: &mut OrderedMap<MetaValue>) -> bool {
    let mut kept = false;
    fields.retain(|_, value| {
        let MetaValue::MetaMap(map) = value else {
            return true;
        };
        if !map.contains_key("conflict") {
            kept |= keep_ours(map);
            return true;
        }
        kept = true;
        match map.remove("conflict-ours") {
            Some(ours) => {
                *value = ours;
                true
            }
            None => false,
        }
    });
    kept
}

struct TrackConflicts<'a> {
    by: &'a Attribution,
    comment_conflicts: HashSet<String>,
}

impl<'a> TrackConflicts<'a> {
    fn new(by: &'a Attribution) -> Self {
        Self {
            by,
            comment_conflicts: HashSet::new(),
        }
    }

    fn change(&self, side: &Attr) -> Option<Attr> {
        let class = if side.has_class("ours") {
            DELETION_CLASS
        } else if side.has_class("theirs") {
            INSERTION_CLASS
        } else {
            return None;
        };
        Some(change_attr(class, self.by))
    }

    fn row(&self, row: &mut Row) {
        if row.attr.has_class("conflict")
            && let Some(change) = self.change(&row.attr)
        {
            for cell in &mut row.cells {
                let content = std::mem::take(&mut cell.content);
                cell.content.push(Block::div(change.clone(), content));
            }
            row.attr = Attr::default();
        }
    }
}

fn change_attr(class: &str, by: &Attribution) -> Attr {
    let author = ("author".into(), by.author().into());
    let date = ("date".into(), by.date().into());
    Attr::new("", vec![class.into()], vec![author, date])
}

impl VisitorMut for TrackConflicts<'_> {
    fn inlines(&mut self, inlines: &mut Vec<Inline>) {
        let is_conflict =
            |inline: &Inline| matches!(inline, Inline::Span(span) if span.0.has_class("conflict"));
        if !inlines.iter().any(is_conflict) {
            return;
        }
        for inline in std::mem::take(inlines) {
            match inline {
                Inline::Span(conflict) if conflict.0.has_class("conflict") => {
                    let mut texts = conflict.1.into_iter().map(|side| match side {
                        Inline::Span(side) => side.1,
                        _ => Vec::new(),
                    });
                    let [mut ours, mut base, mut theirs] =
                        std::array::from_fn(|_| texts.next().unwrap_or_default());
                    let (starts, ends) = match comments::settle(&mut ours, &mut base, &mut theirs) {
                        Settled::Text(text) => {
                            self.comment_conflicts
                                .extend(conflict.0.get("conflict").map(str::to_owned));
                            inlines.extend(text);
                            continue;
                        }
                        Settled::Conflict { starts, ends } => (starts, ends),
                    };
                    inlines.extend(starts);
                    for (class, text) in [(DELETION_CLASS, ours), (INSERTION_CLASS, theirs)] {
                        if !text.is_empty() {
                            inlines.push(Inline::span(change_attr(class, self.by), text));
                        }
                    }
                    inlines.extend(ends);
                }
                inline => inlines.push(inline),
            }
        }
    }

    fn block(&mut self, block: &mut Block) {
        match block {
            Block::Div(marker) if marker.0.has_class("conflict") => {
                marker.0 = Attr::default();
                marker.1.retain_mut(|side| {
                    let Block::Div(side) = side else {
                        return false;
                    };
                    let change = self.change(&side.0).filter(|_| !side.1.is_empty());
                    change.map(|change| side.0 = change).is_some()
                });
            }
            Block::Table(table) => {
                let bodies = table.bodies.iter_mut();
                let rows = bodies.flat_map(|body| body.head.iter_mut().chain(&mut body.body));
                let ends = table.head.rows.iter_mut().chain(&mut table.foot.rows);
                rows.chain(ends).for_each(|row| self.row(row));
            }
            _ => {}
        }
    }
}
