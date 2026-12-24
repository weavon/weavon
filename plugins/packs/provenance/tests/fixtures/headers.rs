//! Bags in an archive with a wrong header, or with two headers for one entry that
//! do not agree.

use weavon_plugin_kit::testing::{RawFile, raw_zip};

use super::archive::{FILE, PAX, pax, tar, tar_entry};
use super::tampered::{Tampered, bag_files, bag_tar, borrowed};

const PAYLOAD: &str = "bag/data/a.txt";
pub(crate) const ENCRYPTED: u16 = 1;
pub(crate) const DATA_DESCRIPTOR: u16 = 1 << 3;
/// The places of the fields in a local header (APPNOTE 4.3.7).
const METHOD: usize = 8;
pub(crate) const CRC: usize = 14;
pub(crate) const COMPRESSED: usize = 18;
const SIZE: usize = 22;

pub(crate) fn bag_zip(change: impl Fn(&mut RawFile)) -> Vec<u8> {
    let files = bag_files().into_iter().map(|(path, bytes)| {
        let is_payload = path == PAYLOAD;
        let mut file = RawFile::stored(path, &bytes);
        if is_payload {
            change(&mut file);
        }
        file
    });
    raw_zip(&files.collect::<Vec<_>>())
}

/// Writes `bytes` at the place `field` of the local header of the payload file.
pub(crate) fn with_local(mut zip: Vec<u8>, field: usize, bytes: &[u8]) -> Vec<u8> {
    const NAME: usize = 30;
    let mut places = 0..zip.len() - NAME;
    let is_header = |at: &usize| {
        zip[*at..].starts_with(b"PK\x03\x04") && zip[at + NAME..].starts_with(PAYLOAD.as_bytes())
    };
    let at = places.find(is_header).expect("the archive has the file") + field;
    zip[at..at + bytes.len()].copy_from_slice(bytes);
    zip
}

fn local_headers() -> Vec<Tampered> {
    const FINDING: &str = "Error | data/a.txt | The entry has a damaged header.";
    let usual = || bag_zip(|_| {});
    let with_flags = |flags: u16, local_flags: u16| {
        bag_zip(|file| {
            file.flags = flags;
            file.local_flags = Some(local_flags);
        })
    };
    let case = |name, file| Tampered {
        name,
        file,
        finding: FINDING,
    };
    vec![
        case(
            "a stored file whose local header tells that it is compressed",
            with_local(usual(), METHOD, &[8, 0]),
        ),
        case(
            "a stored file with an unknown method in its local header",
            with_local(usual(), METHOD, &[99, 0]),
        ),
        case(
            "a file with a different size in its local header",
            with_local(usual(), SIZE, &[5, 0, 0, 0]),
        ),
        case(
            "a file with a different compressed size in its local header",
            with_local(usual(), COMPRESSED, &[5, 0, 0, 0]),
        ),
        case(
            "a file with a zero in the place of its checksum in its local header",
            with_local(usual(), CRC, &[0; 4]),
        ),
        case(
            "a file that has encryption only in its local header",
            with_flags(0, ENCRYPTED),
        ),
        case(
            "a file that has a data descriptor only in its local header",
            with_flags(0, DATA_DESCRIPTOR),
        ),
        case(
            "a file that has a data descriptor only in the directory",
            with_flags(DATA_DESCRIPTOR, 0),
        ),
        case(
            "a file with a data descriptor and a different size",
            with_local(
                with_flags(DATA_DESCRIPTOR, DATA_DESCRIPTOR),
                SIZE,
                &[5, 0, 0, 0],
            ),
        ),
        case(
            "a file with a large size in its local header and no ZIP64 field",
            with_local(usual(), SIZE, &[0xFF; 4]),
        ),
        case(
            "a file with a different size in the ZIP64 field of its local header",
            with_wide_sizes([5, 4]),
        ),
    ]
}

/// `sizes` has the size and the compressed size, in the order of the ZIP64 field
/// (APPNOTE 4.5.3).
pub(crate) fn with_wide_sizes(sizes: [u64; 2]) -> Vec<u8> {
    let field = [&[1, 0, 16, 0][..], &sizes.map(u64::to_le_bytes).concat()].concat();
    let zip = bag_zip(|file| file.local_extra.clone_from(&field));
    with_local(zip, COMPRESSED, &[0xFF; 8])
}

/// Some programs read a size from the pax record, and other programs read it from
/// the header or stop at a sign.
fn pax_numbers() -> Vec<Tampered> {
    const NUMBER: &str = "Error | data/b.txt | A number in the pax records of the entry is wrong.";
    const SIZES: &str = "Error | data/b.txt | The entry has two different sizes.";
    let entry = |size: usize, bytes: &[u8]| tar_entry(FILE, "bag/data/b.txt", size, bytes);
    let sized = |size: &str, entry: Vec<u8>| bag_tar(&[pax(PAX, &format!("size={size}")), entry]);
    let block = [b'x'; 512];
    let signed_length = tar_entry(PAX, "pax", 11, b"+11 a=bcde\n");
    vec![
        Tampered {
            name: "a pax record with a sign before its length",
            file: bag_tar(&[signed_length, entry(4, b"more")]),
            finding: NUMBER,
        },
        Tampered {
            name: "a pax record with a sign before the size",
            file: sized("+4", entry(4, b"more")),
            finding: NUMBER,
        },
        Tampered {
            name: "a pax record with a sign before the size and a zero in the header",
            file: sized("+4", entry(0, b"more")),
            finding: NUMBER,
        },
        Tampered {
            name: "a pax record with a size and a zero in the header",
            file: sized("512", entry(0, &block)),
            finding: SIZES,
        },
        Tampered {
            name: "a pax record with a size that is smaller than the size in the header",
            file: sized("10", entry(512, &block)),
            finding: SIZES,
        },
    ]
}

fn with_path(path: &str, header: &str) -> Vec<u8> {
    [
        pax(PAX, &format!("path={path}")),
        tar_entry(FILE, header, 4, b"more"),
    ]
    .concat()
}

/// Tar entries whose header path a bag cannot have.
fn header_paths() -> Vec<Tampered> {
    let long = |letter: &str| format!("bag/data/{}", letter.repeat(120));
    let (long_x, long_y) = (long("x"), long("y"));
    let long_z = &long("z")[..100];
    let start = format!("bag/data/{}", "x".repeat(87));
    let [first, second] = ["1111", "2222"].map(|end| format!("{start}{end}"));
    let two = |first: [&str; 2], second: [&str; 2]| {
        bag_tar(&[first, second].map(|[path, header]| with_path(path, header)))
    };
    let mut root = bag_files();
    for (path, _) in &mut root {
        *path = path.replacen("bag/", "", 1);
    }
    vec![
        Tampered {
            name: "two pax paths with one header path",
            file: two(
                ["bag/data/b.txt", "bag/data/x.txt"],
                ["bag/data/c.txt", "bag/data/x.txt"],
            ),
            finding: "Error | data/b.txt | A different program can read the path data/x.txt for this entry.",
        },
        Tampered {
            name: "a second pax path with the header path of the first one",
            file: two(
                ["bag/data/b.txt", "bag/data/x.txt"],
                ["bag/data/c.txt", "./bag/data/x.txt"],
            ),
            finding: "Error | data/c.txt | A different program can read the path ./bag/data/x.txt for this entry.",
        },
        Tampered {
            name: "two long pax paths with a header path that is not a part of them",
            file: two([&long_x, long_z], [&long_y, long_z]),
            finding: "Error | data/xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx | A different program can read the path data/zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz for this entry.",
        },
        Tampered {
            name: "two pax paths that fit in a header, with the start of them as the header path",
            file: two([&first, &start], [&second, &start]),
            finding: "Error | data/xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx1111 | A different program can read the path data/xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx for this entry.",
        },
        Tampered {
            name: "a header path that is the folder of a different header path",
            file: two(
                ["bag/data/b.txt", "bag/data/x"],
                ["bag/data/c.txt", "bag/data/x/c.txt"],
            ),
            finding: "Error | data/b.txt | A different program can read the path data/x for this entry.",
        },
        Tampered {
            name: "a header path that is a folder of the bag",
            file: bag_tar(&[with_path("bag/data/b.txt", "bag/data")]),
            finding: "Error | data/b.txt | A different program can read the path data for this entry.",
        },
        Tampered {
            name: "a header path in the path of a payload file",
            file: bag_tar(&[with_path("bag/data/b.txt", "bag/data/a.txt/b.txt")]),
            finding: "Error | data/b.txt | A different program can read the path data/a.txt/b.txt for this entry.",
        },
        Tampered {
            name: "a header path with a backslash",
            file: bag_tar(&[with_path("bag/data/b.txt", "bag/data\\b.txt")]),
            finding: "Error | data/b.txt | A different program can read the path data\\b.txt for this entry.",
        },
        Tampered {
            name: "a header path with an empty part",
            file: bag_tar(&[with_path("bag/data/b.txt", "bag/data//b.txt")]),
            finding: "Error | data/b.txt | A different program can read the path data//b.txt for this entry.",
        },
        Tampered {
            name: "a header path that is the folder of the archive",
            file: tar(&borrowed(&root), &[with_path("data/b.txt", "./")]),
            finding: "Error | data/b.txt | A different program can read the path ./ for this entry.",
        },
    ]
}

pub(crate) fn cases() -> Vec<Tampered> {
    let mut cases = local_headers();
    cases.extend(pax_numbers());
    cases.extend(header_paths());
    cases
}
