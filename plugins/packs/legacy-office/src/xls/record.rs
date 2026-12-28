use weavon_plugin_kit::work::{check_fuel, push};
use weavon_plugin_sdk::Failure;

use crate::bytes::{slice, u16_at};

/// The record types of MS-XLS section 2.3 that the reader uses.
pub(super) mod kind {
    pub(in crate::xls) const FORMULA: u16 = 0x0006;
    pub(in crate::xls) const EOF: u16 = 0x000A;
    pub(in crate::xls) const DATE_1904: u16 = 0x0022;
    pub(in crate::xls) const FILE_PASS: u16 = 0x002F;
    pub(in crate::xls) const CONTINUE: u16 = 0x003C;
    pub(in crate::xls) const BOUND_SHEET: u16 = 0x0085;
    pub(in crate::xls) const MUL_RK: u16 = 0x00BD;
    pub(in crate::xls) const XF: u16 = 0x00E0;
    pub(in crate::xls) const MERGE_CELLS: u16 = 0x00E5;
    pub(in crate::xls) const SST: u16 = 0x00FC;
    pub(in crate::xls) const LABEL_SST: u16 = 0x00FD;
    pub(in crate::xls) const NUMBER: u16 = 0x0203;
    pub(in crate::xls) const LABEL: u16 = 0x0204;
    pub(in crate::xls) const BOOL_ERR: u16 = 0x0205;
    pub(in crate::xls) const STRING: u16 = 0x0207;
    pub(in crate::xls) const RK: u16 = 0x027E;
    pub(in crate::xls) const FORMAT: u16 = 0x041E;
    pub(in crate::xls) const BOF: u16 = 0x0809;
}

const HEADER: usize = 4;
const MAX_RECORDS: usize = 32 << 20;

#[derive(Clone, Copy)]
pub(super) struct Record<'a> {
    pub(super) kind: u16,
    pub(super) body: &'a [u8],
}

pub(super) struct Records<'a> {
    stream: &'a [u8],
    at: usize,
    left: usize,
}

impl<'a> Records<'a> {
    pub(super) fn new(stream: &'a [u8], at: usize) -> Result<Self, Failure> {
        let mut records = Records {
            stream,
            at: 0,
            left: MAX_RECORDS,
        };
        records.seek(at)?;
        Ok(records)
    }

    pub(super) fn seek(&mut self, at: usize) -> Result<(), Failure> {
        if at >= self.stream.len() {
            return Err(Failure::Malformed);
        }
        self.at = at;
        Ok(())
    }

    fn peek(&self) -> Result<Option<Record<'a>>, Failure> {
        let Some(kind) = u16_at(self.stream, self.at) else {
            return Ok(None);
        };
        let body = u16_at(self.stream, self.at + 2)
            .and_then(|len| slice(self.stream, self.at + HEADER, len.into()))
            .ok_or(Failure::Malformed)?;
        Ok(Some(Record { kind, body }))
    }

    pub(super) fn next(&mut self) -> Result<Option<Record<'a>>, Failure> {
        check_fuel(0)?;
        let record = self.peek()?;
        if let Some(record) = record {
            self.left = self.left.checked_sub(1).ok_or(Failure::Limit)?;
            self.at += HEADER + record.body.len();
        }
        Ok(record)
    }

    pub(super) fn joined(&mut self, first: &'a [u8]) -> Result<Vec<&'a [u8]>, Failure> {
        let mut parts = vec![first];
        while let Some(record) = self.peek()?
            && record.kind == kind::CONTINUE
        {
            self.next()?;
            push(&mut parts, record.body)?;
        }
        Ok(parts)
    }
}
