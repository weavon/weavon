//! Writes messages as Pandoc JSON, one block at a time.
//!
//! The document has the bytes of `pandoc -t json`: the API version, the
//! metadata, then the blocks. [`DocumentWriter`] writes each block when it
//! is complete, and writes a block quote as its start, its blocks and its
//! end, so no part of the output is in memory as a whole.

use std::io::Write;

use weavon_ast::json::value_to_json;
use weavon_ast::{
    API_VERSION, Attr, Block, Caption, Cell, ColSpec, Inline, Meta, MetaValue, Row, Table,
    TableBody, TableFoot, TableHead,
};

use crate::MailError;
use crate::html::html_to_text;
use crate::model::{Body, Mail};
use crate::text;

/// A Pandoc JSON document that is open for blocks.
pub(crate) struct DocumentWriter<'a> {
    out: &'a mut dyn Write,
    /// One entry for the block list of the document and one for each open
    /// block quote: `true` until the list has a block.
    empty: Vec<bool>,
}

impl<'a> DocumentWriter<'a> {
    /// Writes the start of a document with `meta`.
    pub(crate) fn new(out: &'a mut dyn Write, meta: &Meta) -> Result<Self, MailError> {
        let [major, minor, patch, build] = API_VERSION;
        let mut doc = DocumentWriter {
            out,
            empty: vec![true],
        };
        let start = format!(
            "{{\"pandoc-api-version\":[{major},{minor},{patch},{build}],\"meta\":{},\"blocks\":[",
            value_to_json(meta)
        );
        doc.write(start.as_bytes())?;
        Ok(doc)
    }

    /// Writes the start of a document with no metadata, for the messages of
    /// an archive.
    pub(crate) fn archive(out: &'a mut dyn Write) -> Result<Self, MailError> {
        DocumentWriter::new(out, &Meta::default())
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), MailError> {
        self.out.write_all(bytes).map_err(|_| MailError::Output)
    }

    fn separate(&mut self) -> Result<(), MailError> {
        match self.empty.last_mut() {
            Some(empty) if *empty => {
                *empty = false;
                Ok(())
            }
            _ => self.write(b","),
        }
    }

    pub(crate) fn block(&mut self, block: &Block) -> Result<(), MailError> {
        self.separate()?;
        self.write(value_to_json(block).as_bytes())
    }

    pub(crate) fn open_quote(&mut self) -> Result<(), MailError> {
        self.separate()?;
        self.write(br#"{"t":"BlockQuote","c":["#)?;
        self.empty.push(true);
        Ok(())
    }

    pub(crate) fn close_quote(&mut self) -> Result<(), MailError> {
        if self.empty.len() > 1 {
            self.empty.pop();
            self.write(b"]}")?;
        }
        Ok(())
    }

    /// Closes each open block quote and the document.
    pub(crate) fn finish(mut self) -> Result<(), MailError> {
        while self.empty.len() > 1 {
            self.close_quote()?;
        }
        self.write(b"]}")
    }
}

/// Writes the document of one message: its metadata, its header fields,
/// its body and its attachment table.
pub(crate) fn single(out: &mut dyn Write, mail: &Mail) -> Result<(), MailError> {
    let mut meta = Meta::default();
    let fields = [
        ("title", &mail.subject),
        ("author", &mail.from),
        ("date", &mail.date),
        ("message-id", &mail.message_id),
    ];
    for (key, value) in fields {
        if let Some(value) = value {
            meta.insert(key, MetaValue::MetaInlines(text::inlines(value)));
        }
    }
    let mut doc = DocumentWriter::new(out, &meta)?;
    write_message(&mut doc, mail, 1)?;
    doc.finish()
}

/// Writes one message of an archive under a level 1 heading.
pub(crate) fn archive_entry(doc: &mut DocumentWriter<'_>, mail: &Mail) -> Result<(), MailError> {
    let subject = mail.subject.as_deref().unwrap_or("(no subject)");
    doc.block(&Block::header(1, Attr::default(), text::inlines(subject)))?;
    write_message(doc, mail, 2)
}

fn write_message(
    doc: &mut DocumentWriter<'_>,
    mail: &Mail,
    section_level: i64,
) -> Result<(), MailError> {
    let fields = [
        ("From", &mail.from),
        ("To", &mail.to),
        ("Cc", &mail.cc),
        ("Date", &mail.date),
    ];
    let items: Vec<(Vec<Inline>, Vec<Vec<Block>>)> = fields
        .into_iter()
        .filter_map(|(label, value)| {
            let value = value.as_deref()?;
            Some((
                text::inlines(label),
                vec![vec![Block::Plain(text::inlines(value))]],
            ))
        })
        .collect();
    if !items.is_empty() {
        doc.block(&Block::DefinitionList(items))?;
    }
    match &mail.body {
        Body::Text(body) => text::write_text(doc, body)?,
        Body::Html(body) => text::write_text(doc, &html_to_text(body))?,
        Body::Empty => {}
    }
    if !mail.attachments.is_empty() {
        let heading = text::inlines("Attachments");
        doc.block(&Block::header(section_level, Attr::default(), heading))?;
        doc.block(&attachment_table(mail))?;
    }
    Ok(())
}

fn cell(text: &str) -> Cell {
    let inlines = text::inlines(text);
    Cell {
        content: if inlines.is_empty() {
            Vec::new()
        } else {
            vec![Block::Plain(inlines)]
        },
        ..Cell::default()
    }
}

fn row(cells: [&str; 3]) -> Row {
    Row {
        attr: Attr::default(),
        cells: cells.map(cell).into(),
    }
}

fn attachment_table(mail: &Mail) -> Block {
    let rows = mail
        .attachments
        .iter()
        .map(|attachment| {
            let size = attachment.size.map(|size| size.to_string());
            row([
                &attachment.name,
                attachment.media_type.as_deref().unwrap_or_default(),
                size.as_deref().unwrap_or_default(),
            ])
        })
        .collect();
    Block::Table(Box::new(Table {
        attr: Attr::default(),
        caption: Caption::default(),
        col_specs: vec![ColSpec::default(); 3],
        head: TableHead {
            attr: Attr::default(),
            rows: vec![row(["Name", "Type", "Size (bytes)"])],
        },
        bodies: vec![TableBody {
            body: rows,
            ..TableBody::default()
        }],
        foot: TableFoot::default(),
    }))
}
