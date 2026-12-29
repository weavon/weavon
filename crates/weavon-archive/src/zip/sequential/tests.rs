use weavon_core::CompatMode;

use super::super::{Archive, ArchiveError, ArchiveLimits, ArchiveOpenError, ArchiveWriter};
use super::*;

const VERSION_NEEDED: &str = "This archive requires zip >= 2.0 to extract.";

/// The fields of a header that a case changes, by their offset from the
/// header signature (APPNOTE.TXT 4.3.7 and 4.3.12).
const LOCAL_METHOD: usize = 8;
const CENTRAL_VERSION_NEEDED: usize = 6;
const CENTRAL_METHOD: usize = 10;
const CENTRAL_OFFSET: usize = 42;

struct Fixture {
    bytes: Vec<u8>,
    locals: [usize; 2],
    centrals: [usize; 2],
}

impl Fixture {
    fn new() -> Self {
        let mut writer = ArchiveWriter::new();
        writer.write_deflated("first.txt", b"first").unwrap();
        writer.write_deflated("second.txt", b"second").unwrap();
        let bytes = writer.finish().unwrap();
        let starts = |signature: &[u8]| {
            let mut found = bytes
                .windows(4)
                .enumerate()
                .filter(|(_, window)| *window == signature)
                .map(|(at, _)| at);
            [found.next().unwrap(), found.next().unwrap()]
        };
        let (locals, centrals) = (starts(b"PK\x03\x04"), starts(b"PK\x01\x02"));
        Fixture {
            bytes,
            locals,
            centrals,
        }
    }

    fn set16(mut self, at: usize, value: u16) -> Self {
        self.bytes[at..at + 2].copy_from_slice(&value.to_le_bytes());
        self
    }

    fn set32(mut self, at: usize, value: u32) -> Self {
        self.bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
        self
    }

    fn central_version(self, entry: usize, version: u16) -> Self {
        let at = self.centrals[entry] + CENTRAL_VERSION_NEEDED;
        self.set16(at, version)
    }

    fn central_method(self, entry: usize, method: u16) -> Self {
        let at = self.centrals[entry] + CENTRAL_METHOD;
        self.set16(at, method)
    }

    fn central_offset(self, entry: usize, offset: u32) -> Self {
        let at = self.centrals[entry] + CENTRAL_OFFSET;
        self.set32(at, offset)
    }

    fn cut(mut self, len: usize) -> Self {
        self.bytes.truncate(len);
        self
    }

    fn compat(&self) -> Result<Vec<u8>, ArchiveOpenError> {
        let mut archive =
            Archive::open_in_mode(&self.bytes, ArchiveLimits::default(), CompatMode::Pandoc)?;
        Ok(archive.read("second.txt")?.unwrap_or_default())
    }
}

fn malformed(fault: Malformed) -> Result<Vec<u8>, ArchiveOpenError> {
    Err(ArchiveOpenError::Malformed(fault))
}

#[test]
fn compat_mode_refuses_a_central_entry_that_needs_a_version_above_2_0() {
    for version in [21, 45, 63, 0x00FF, 0x0315, 0x8015, 0xFFFF] {
        for entry in [0, 1] {
            let opened = Fixture::new().central_version(entry, version).compat();
            assert_eq!(opened, malformed(Malformed::VersionNeeded(version)));
            assert_eq!(
                opened.unwrap_err().to_string(),
                VERSION_NEEDED,
                "{version:#06x}"
            );
        }
    }
}

#[test]
fn compat_mode_reads_only_the_low_byte_of_the_version() {
    for version in [0, 10, 20, 0x0100, 0x0314, 0xFF14] {
        let fixture = Fixture::new().central_version(0, version);
        assert_eq!(fixture.compat(), Ok(b"second".to_vec()), "{version:#06x}");
    }
}

#[test]
fn native_mode_reads_an_entry_that_needs_zip64() {
    let fixture = Fixture::new().central_version(1, 45);
    let mut archive = Archive::open(&fixture.bytes, ArchiveLimits::default()).unwrap();
    assert_eq!(archive.read("second.txt"), Ok(Some(b"second".to_vec())));
}

#[test]
fn the_version_and_the_method_stop_compat_mode_as_soon_as_they_are_read() {
    let fixture = Fixture::new();
    let first = fixture.centrals[0];
    assert_eq!(
        Fixture::new()
            .central_version(0, 45)
            .central_method(0, 99)
            .compat(),
        malformed(Malformed::VersionNeeded(45))
    );
    assert_eq!(
        Fixture::new()
            .central_version(0, 45)
            .cut(first + 10)
            .compat(),
        malformed(Malformed::VersionNeeded(45))
    );
    assert_eq!(
        Fixture::new()
            .central_version(0, 45)
            .cut(first + 7)
            .compat(),
        Err(ArchiveError::NotEnoughBytes.into())
    );
    assert_eq!(
        Fixture::new()
            .central_method(0, 99)
            .cut(first + 12)
            .compat(),
        malformed(Malformed::UnknownMethod(99))
    );
    assert_eq!(
        Fixture::new()
            .central_method(0, 99)
            .cut(first + 11)
            .compat(),
        Err(ArchiveError::NotEnoughBytes.into())
    );
}

#[test]
fn compat_mode_checks_each_central_entry_in_turn_and_then_the_end_record() {
    let fixture = Fixture::new();
    let end = fixture.bytes.len();
    let second_central = fixture.centrals[1];
    let cases = [
        (
            Fixture::new().central_method(0, 99).central_version(1, 45),
            malformed(Malformed::UnknownMethod(99)),
        ),
        (
            Fixture::new().central_offset(0, 1).central_version(1, 45),
            malformed(Malformed::NoDataAtOffset(1)),
        ),
        (
            Fixture::new().central_offset(1, 1).central_version(0, 45),
            malformed(Malformed::VersionNeeded(45)),
        ),
        (
            Fixture::new().central_offset(0, 1).central_method(1, 99),
            malformed(Malformed::NoDataAtOffset(1)),
        ),
        (
            Fixture::new().central_offset(0, 1).cut(second_central + 10),
            malformed(Malformed::NoDataAtOffset(1)),
        ),
        (
            Fixture::new().central_offset(0, 1).cut(end - 10),
            malformed(Malformed::NoDataAtOffset(1)),
        ),
        (
            Fixture::new().central_version(1, 45).cut(end - 10),
            malformed(Malformed::VersionNeeded(45)),
        ),
        (
            Fixture::new().cut(end - 10),
            Err(ArchiveError::NotEnoughBytes.into()),
        ),
    ];
    for (index, (fixture, expected)) in cases.into_iter().enumerate() {
        assert_eq!(fixture.compat(), expected, "case {index}");
    }
}

#[test]
fn compat_mode_reads_each_local_entry_before_a_central_entry() {
    let fixture = Fixture::new();
    let second_local = fixture.locals[1];
    assert_eq!(
        Fixture::new()
            .set16(second_local + LOCAL_METHOD, 99)
            .central_version(0, 45)
            .compat(),
        malformed(Malformed::UnknownMethod(99))
    );
}

#[test]
fn compat_reads_the_whole_stream_despite_an_incorrect_central_size() {
    for hint in [0, 1, 5, 6, 7, u32::MAX] {
        let zip = Fixture::new();
        let offset = zip.centrals[1] + 24;
        assert_eq!(zip.set32(offset, hint).compat().unwrap(), b"second");
    }
}
