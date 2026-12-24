//! The properties of a character that are true or false.

pub(crate) const EXTEND: u16 = 1 << 0;
pub(crate) const PICTOGRAPHIC: u16 = 1 << 1;
pub(crate) const PICTURE: u16 = 1 << 2;
pub(crate) const CJK: u16 = 1 << 3;
pub(crate) const KEEP_ALL: u16 = 1 << 4;
pub(crate) const HANGUL_L: u16 = 1 << 5;
pub(crate) const HANGUL_V: u16 = 1 << 6;
pub(crate) const HANGUL_T: u16 = 1 << 7;
pub(crate) const HANGUL_SYLLABLE: u16 = 1 << 8;
/// The number of flags. A value of the table has the script above them.
pub(crate) const BITS: u32 = 9;
