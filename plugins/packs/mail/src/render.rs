//! Writes messages as Pandoc JSON, one block at a time, so no part of the output is in
//! memory as a whole.

use std::io::Write;

use weavon_ast::Meta;
use weavon_plugin_kit::doc::{Cell, DocumentWriter, meta_text};
use weavon_plugin_kit::work::{Kept, release};
use weavon_plugin_sdk::Failure;

use crate::html::html_to_text;
use crate::model::{Body, Mail};
use crate::text::write_text;

pub(crate) fn single(out: &mut dyn Write, mail: Mail) -> Result<(), Failure> {
    let mut meta = Kept::new(Meta::default());
    let fields = [
        ("title", &mail.subject),
        ("author", &mail.from),
        ("date", &mail.date),
        ("message-id", &mail.message_id),
    ];
    for (key, value) in fields {
        if let Some(value) = value.as_deref().and_then(meta_text) {
            meta.insert(key, value);
        }
    }
    let mut doc = DocumentWriter::start(out, meta)?;
    write_message(&mut doc, mail, 1)?;
    doc.finish()
}

pub(crate) fn archive_entry(doc: &mut DocumentWriter<'_>, mail: Mail) -> Result<(), Failure> {
    doc.heading(1, mail.subject.as_deref().unwrap_or("(no subject)"))?;
    write_message(doc, mail, 2)
}

fn write_message(
    doc: &mut DocumentWriter<'_>,
    mail: Mail,
    section_level: i64,
) -> Result<(), Failure> {
    const UNITS_PER_ATTACHMENT: u64 = 400;
    let fields = [
        ("From", &mail.from),
        ("To", &mail.to),
        ("Cc", &mail.cc),
        ("Date", &mail.date),
    ];
    let mut fields = fields
        .into_iter()
        .filter_map(|(label, value)| Some((label, Cell::text(value.as_deref()?))))
        .peekable();
    if fields.peek().is_some() {
        doc.definitions(fields)?;
    }
    match mail.body {
        Body::Text(body) => write_text(doc, &body)?,
        Body::Html(body) => write_text(doc, &html_to_text(&body))?,
        Body::Empty => {}
    }
    if !mail.attachments.is_empty() {
        doc.heading(section_level, "Attachments")?;
        let head = ["Name", "Type", "Size (bytes)"].map(Cell::text);
        let rows = mail.attachments.iter().map(|attachment| {
            let size = attachment.size.map(|size| size.to_string());
            let media_type = attachment.media_type.as_deref();
            vec![
                Cell::text(&attachment.name),
                Cell::text(media_type.unwrap_or_default()),
                Cell::text(size.as_deref().unwrap_or_default()),
            ]
        });
        doc.table(&head, rows)?;
    }
    let units = mail.attachments.len() as u64 * UNITS_PER_ATTACHMENT;
    release(mail.attachments, units);
    Ok(())
}
