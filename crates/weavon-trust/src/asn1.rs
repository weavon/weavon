mod ber;
pub(crate) mod oid;
mod reader;
mod time;
pub(crate) mod writer;

pub(crate) use ber::definite;
pub use reader::DerError;
pub(crate) use reader::{Reader, Result, Tlv, boolean, integer, saturating_number, unsigned};
pub(crate) use time::{read_stamp_time, read_time, write_pdf_time};

pub(crate) const BOOLEAN: u8 = 0x01;
pub(crate) const INTEGER: u8 = 0x02;
pub(crate) const BIT_STRING: u8 = 0x03;
pub(crate) const OCTET_STRING: u8 = 0x04;
pub(crate) const NULL: u8 = 0x05;
pub(crate) const OID: u8 = 0x06;
pub(crate) const UTC_TIME: u8 = 0x17;
pub(crate) const GENERALIZED_TIME: u8 = 0x18;
pub(crate) const SEQUENCE: u8 = 0x30;
pub(crate) const SET: u8 = 0x31;

pub(crate) const fn context(number: u8) -> u8 {
    0xA0 | number
}
