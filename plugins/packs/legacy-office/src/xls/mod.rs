//! Excel workbooks (MS-XLS). The `Workbook` stream is a sequence of BIFF8
//! records. The first substream has the shared strings, the number formats,
//! and the sheet names. Each worksheet has a substream of its own.

mod number;
mod record;
mod sheet;
mod strings;

use std::io::Write;

use weavon_ast::{Attr, Block};
use weavon_plugin_kit::doc::{DocumentWriter, words};
use weavon_plugin_sdk::Failure;

use crate::bytes::{index, u16_at, u32_at};
use crate::container::Container;
use crate::{Budget, summary};

use number::NumberFormats;
use record::{Records, kind};
use strings::Text;

const BIFF8: u16 = 0x0600;
const GLOBALS: u16 = 0x0005;

struct SheetEntry {
    name: String,
    offset: usize,
}

#[derive(Default)]
struct Workbook {
    sheets: Vec<SheetEntry>,
    strings: Vec<Box<str>>,
    numbers: NumberFormats,
}

impl Workbook {
    fn read(stream: &[u8]) -> Result<Self, Failure> {
        let mut records = Records::new(stream, 0)?;
        let start = records.next()?.ok_or(Failure::Malformed)?;
        if start.kind != kind::BOF || u16_at(start.body, 0) != Some(BIFF8) {
            return Err(Failure::UnknownFormat);
        }
        if u16_at(start.body, 2) != Some(GLOBALS) {
            return Err(Failure::Malformed);
        }
        let mut workbook = Workbook::default();
        while let Some(record) = records.next()? {
            let body = record.body;
            match record.kind {
                kind::EOF => return Ok(workbook),
                kind::FILE_PASS => return Err(Failure::Encrypted),
                kind::BOUND_SHEET => workbook.sheets.extend(sheet_entry(body)?),
                kind::SST => workbook.strings = strings::shared(&records.joined(body)?)?,
                kind::DATE_1904 => workbook.numbers.date_1904 = u16_at(body, 0) == Some(1),
                kind::FORMAT => {
                    let id = u16_at(body, 0).ok_or(Failure::Malformed)?;
                    let code = Text::new(&[body]).skip(2)?.unicode()?;
                    workbook.numbers.define(id, &code);
                }
                kind::XF => {
                    let format = u16_at(body, 2).ok_or(Failure::Malformed)?;
                    workbook.numbers.cell_formats.push(format);
                }
                _ => {}
            }
        }
        Err(Failure::Malformed)
    }
}

fn sheet_entry(body: &[u8]) -> Result<Option<SheetEntry>, Failure> {
    const WORKSHEET: u8 = 0;
    let offset = u32_at(body, 0).ok_or(Failure::Malformed)?;
    if body.get(5) != Some(&WORKSHEET) {
        return Ok(None);
    }
    Ok(Some(SheetEntry {
        name: Text::new(&[body]).skip(6)?.short_unicode()?,
        offset: index(offset),
    }))
}

pub(crate) fn write(
    container: &Container<'_>,
    stream: &str,
    out: &mut dyn Write,
) -> Result<(), Failure> {
    let stream = container.stream(stream)?;
    let workbook = Workbook::read(&stream)?;
    let mut budget = Budget::new();
    let mut doc = DocumentWriter::start(out, &summary::read(container)?)?;
    let mut records = Records::new(&stream, 0)?;
    for (number, entry) in (1..).zip(&workbook.sheets) {
        let attr = Attr::new(format!("sheet-{number}"), Vec::new(), Vec::new());
        doc.block(&Block::header(2, attr, words(&entry.name)))?;
        records.seek(entry.offset)?;
        if let Some(table) = sheet::read(&mut records, &workbook, &mut budget)? {
            doc.block(&table)?;
        }
    }
    doc.finish()
}
