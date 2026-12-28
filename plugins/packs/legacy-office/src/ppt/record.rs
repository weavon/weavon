use weavon_plugin_kit::work::check_fuel;
use weavon_plugin_sdk::Failure;

use crate::bytes::{index, slice, u16_at, u32_at};

/// The record types of MS-PPT section 2.13.24 and MS-ODRAW that the reader
/// uses.
pub(super) mod kind {
    pub(in crate::ppt) const DOCUMENT: u16 = 0x03E8;
    pub(in crate::ppt) const SLIDE: u16 = 0x03EE;
    pub(in crate::ppt) const SLIDE_ATOM: u16 = 0x03EF;
    pub(in crate::ppt) const NOTES: u16 = 0x03F0;
    pub(in crate::ppt) const ENVIRONMENT: u16 = 0x03F2;
    pub(in crate::ppt) const SLIDE_PERSIST_ATOM: u16 = 0x03F3;
    pub(in crate::ppt) const MAIN_MASTER: u16 = 0x03F8;
    pub(in crate::ppt) const EXTERNAL_OBJECTS: u16 = 0x0409;
    pub(in crate::ppt) const DRAWING: u16 = 0x040C;
    pub(in crate::ppt) const LIST: u16 = 0x07D0;
    pub(in crate::ppt) const FONT_COLLECTION: u16 = 0x07D5;
    pub(in crate::ppt) const PLACEHOLDER_ATOM: u16 = 0x0BC3;
    pub(in crate::ppt) const OUTLINE_TEXT_REF_ATOM: u16 = 0x0F9E;
    pub(in crate::ppt) const TEXT_HEADER_ATOM: u16 = 0x0F9F;
    pub(in crate::ppt) const TEXT_CHARS_ATOM: u16 = 0x0FA0;
    pub(in crate::ppt) const STYLE_TEXT_PROP_ATOM: u16 = 0x0FA1;
    pub(in crate::ppt) const TEXT_MASTER_STYLE_ATOM: u16 = 0x0FA3;
    pub(in crate::ppt) const TEXT_BYTES_ATOM: u16 = 0x0FA8;
    pub(in crate::ppt) const STYLE_TEXT_PROP_9_ATOM: u16 = 0x0FAC;
    pub(in crate::ppt) const OUTLINE_TEXT_PROPS_9: u16 = 0x0FAE;
    pub(in crate::ppt) const OUTLINE_TEXT_PROPS_HEADER_9_ATOM: u16 = 0x0FAF;
    pub(in crate::ppt) const FONT_ENTITY_ATOM: u16 = 0x0FB7;
    pub(in crate::ppt) const C_STRING: u16 = 0x0FBA;
    pub(in crate::ppt) const EXTERNAL_HYPERLINK_ATOM: u16 = 0x0FD3;
    pub(in crate::ppt) const EXTERNAL_HYPERLINK: u16 = 0x0FD7;
    pub(in crate::ppt) const SLIDE_NUMBER_ATOM: u16 = 0x0FD8;
    pub(in crate::ppt) const TEXT_INTERACTIVE_INFO_ATOM: u16 = 0x0FDF;
    pub(in crate::ppt) const SLIDE_LIST_WITH_TEXT: u16 = 0x0FF0;
    pub(in crate::ppt) const INTERACTIVE_INFO: u16 = 0x0FF2;
    pub(in crate::ppt) const INTERACTIVE_INFO_ATOM: u16 = 0x0FF3;
    pub(in crate::ppt) const USER_EDIT_ATOM: u16 = 0x0FF5;
    pub(in crate::ppt) const CURRENT_USER_ATOM: u16 = 0x0FF6;
    pub(in crate::ppt) const DATE_TIME_ATOM: u16 = 0x0FF7;
    pub(in crate::ppt) const GENERIC_DATE_ATOM: u16 = 0x0FF8;
    pub(in crate::ppt) const HEADER_ATOM: u16 = 0x0FF9;
    pub(in crate::ppt) const FOOTER_ATOM: u16 = 0x0FFA;
    pub(in crate::ppt) const RTF_DATE_TIME_ATOM: u16 = 0x1015;
    pub(in crate::ppt) const PROG_TAGS: u16 = 0x1388;
    pub(in crate::ppt) const PROG_BINARY_TAG: u16 = 0x138A;
    pub(in crate::ppt) const BINARY_TAG_DATA: u16 = 0x138B;
    pub(in crate::ppt) const PERSIST_DIRECTORY_ATOM: u16 = 0x1772;
    pub(in crate::ppt) const OFFICE_ART_DRAWING: u16 = 0xF002;
    pub(in crate::ppt) const OFFICE_ART_GROUP: u16 = 0xF003;
    pub(in crate::ppt) const OFFICE_ART_SHAPE: u16 = 0xF004;
    pub(in crate::ppt) const OFFICE_ART_FSP: u16 = 0xF00A;
    pub(in crate::ppt) const OFFICE_ART_CLIENT_TEXTBOX: u16 = 0xF00D;
    pub(in crate::ppt) const OFFICE_ART_CHILD_ANCHOR: u16 = 0xF00F;
    pub(in crate::ppt) const OFFICE_ART_CLIENT_DATA: u16 = 0xF011;
    pub(in crate::ppt) const OFFICE_ART_TERTIARY_OPTIONS: u16 = 0xF122;
}

const HEADER: usize = 8;

#[derive(Debug, Clone, Copy)]
pub(super) struct Record<'a> {
    pub(super) instance: u16,
    pub(super) kind: u16,
    pub(super) body: &'a [u8],
}

impl<'a> Record<'a> {
    pub(super) fn at(stream: &'a [u8], at: usize) -> Option<Self> {
        let header = slice(stream, at, HEADER)?;
        let len = index(u32_at(header, 4)?);
        Some(Record {
            instance: u16_at(header, 0)? >> 4,
            kind: u16_at(header, 2)?,
            body: slice(stream, at + HEADER, len)?,
        })
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Records<'a>(&'a [u8]);

impl<'a> Iterator for Records<'a> {
    type Item = Result<Record<'a>, Failure>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.0.len() < HEADER {
            return None;
        }
        if let Err(failure) = check_fuel(0) {
            self.0 = &[];
            return Some(Err(failure));
        }
        let record = Record::at(self.0, 0);
        let used = record.map_or(self.0.len(), |record| HEADER + record.body.len());
        self.0 = self.0.get(used..).unwrap_or_default();
        Some(record.ok_or(Failure::Malformed))
    }
}

pub(super) fn records(container: &[u8]) -> Records<'_> {
    Records(container)
}

pub(super) fn find(container: &[u8], kind: u16) -> Result<Option<&[u8]>, Failure> {
    for record in records(container) {
        let record = record?;
        if record.kind == kind {
            return Ok(Some(record.body));
        }
    }
    Ok(None)
}

pub(super) fn find_path<'a>(
    container: &'a [u8],
    path: &[u16],
) -> Result<Option<&'a [u8]>, Failure> {
    let mut body = container;
    for &kind in path {
        let Some(found) = find(body, kind)? else {
            return Ok(None);
        };
        body = found;
    }
    Ok(Some(body))
}
