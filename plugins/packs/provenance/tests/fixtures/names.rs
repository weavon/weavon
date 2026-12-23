//! Bags in a ZIP archive with an entry that has more than one name.

use provenance::digest::Algorithm;
use weavon_plugin_kit::testing::{RawFile, raw_zip};

use super::tampered::{Tampered, bag_files};

const UTF8_NAME: u16 = 1 << 11;

fn bag_with_two_names(
    raw: &str,
    other: &str,
    change: impl FnOnce(&mut RawFile, Vec<u8>),
) -> Vec<u8> {
    let files = bag_files().into_iter();
    let (payload, files): (Vec<_>, Vec<_>) = files.partition(|(path, _)| path == "bag/data/a.txt");
    let files = files.into_iter();
    let mut files: Vec<_> = files
        .map(|(path, bytes)| RawFile::stored(path, &bytes))
        .collect();
    let mut file = RawFile::stored(raw, &payload[0].1);
    let field = file.unicode_path(other);
    change(&mut file, field);
    files.push(file);
    raw_zip(&files)
}

fn fields() -> Vec<Tampered> {
    const OUTSIDE: &str = "bag/../../b.txt";
    const PAYLOAD: &str = "bag/data/a.txt";
    let in_directory = |file: &mut RawFile, field| file.extra = field;
    let in_header = |file: &mut RawFile, field| file.local_extra = field;
    let with_flag = |file: &mut RawFile, field| {
        file.flags = UTF8_NAME;
        file.extra = field;
    };
    vec![
        Tampered {
            name: "a path out of the bag with a second path in the directory",
            file: bag_with_two_names(OUTSIDE, PAYLOAD, in_directory),
            finding: "Error | data/a.txt | A different program can read the path ../../b.txt for this entry.",
        },
        Tampered {
            name: "a path out of the bag in UTF-8 with a second path in the directory",
            file: bag_with_two_names(OUTSIDE, PAYLOAD, with_flag),
            finding: "Error | ../../b.txt | The path goes out of the bag.",
        },
        Tampered {
            name: "a path in UTF-8 with a second path out of the bag",
            file: bag_with_two_names(PAYLOAD, OUTSIDE, with_flag),
            finding: "Error | data/a.txt | A different program can read the path ../../b.txt for this entry.",
        },
        Tampered {
            name: "a second path out of the bag in the header of the file",
            file: bag_with_two_names(PAYLOAD, OUTSIDE, in_header),
            finding: "Error | data/a.txt | A different program can read the path ../../b.txt for this entry.",
        },
        Tampered {
            name: "a path with a different path in the directory",
            file: bag_with_two_names("bag/data/b.txt", PAYLOAD, in_directory),
            finding: "Error | data/a.txt | A different program can read the path data/b.txt for this entry.",
        },
    ]
}

const GOOD: &[u8] = b"good";
const EVIL: &[u8] = b"evil";
const MANIFEST: &str = "bag/manifest-sha256.txt";
const SECRET: &str = "bag/data/secret.txt";
const CAFE: &str = "bag/data/caf\u{E9}.txt";

fn named(raw: impl Into<Vec<u8>>, flags: u16, field: Option<&str>, bytes: &[u8]) -> RawFile {
    let mut file = RawFile::stored(raw, bytes);
    file.flags = flags;
    file.extra = field.map_or(Vec::new(), |name| file.unicode_path(name));
    file
}

/// A bag in the folder `root` with the entries `payload`. The manifest has the
/// digest of each file of `files`, and it is in the entry `manifest`.
fn bag(
    root: &str,
    manifest: (&str, Option<&str>),
    files: &[(&str, &[u8])],
    payload: Vec<RawFile>,
) -> Vec<u8> {
    let lines = files.iter();
    let lines = lines.map(|(path, bytes)| {
        let path = path.strip_prefix("bag/").unwrap_or(path);
        format!("{}  {path}\n", Algorithm::Sha256.digest(bytes))
    });
    let lines: String = lines.collect();
    let version = b"BagIt-Version: 1.0\nTag-File-Character-Encoding: UTF-8\n";
    let mut entries = vec![
        RawFile::stored(format!("{root}bagit.txt"), version),
        named(manifest.0, 0, manifest.1, lines.as_bytes()),
    ];
    entries.extend(payload);
    raw_zip(&entries)
}

/// The first name of the last entry agrees with the manifest. A different
/// program uses the second name.
fn names_that_are_not_ascii() -> Vec<Tampered> {
    let both = [(SECRET, GOOD), (CAFE, EVIL)];
    let hidden = |raw: &str| {
        let entry = named(raw, 0, Some(CAFE), EVIL);
        bag("bag/", (MANIFEST, None), &[(CAFE, EVIL)], vec![entry])
    };
    vec![
        Tampered {
            name: "a field with the path of a different file",
            file: bag(
                "bag/",
                (MANIFEST, None),
                &both,
                vec![
                    named(SECRET, 0, None, GOOD),
                    named(CAFE, UTF8_NAME, Some(SECRET), EVIL),
                ],
            ),
            finding: "Error | data/caf\u{E9}.txt | A different program can read the path data/secret.txt for this entry.",
        },
        Tampered {
            name: "a stored path of a different file",
            file: bag(
                "bag/",
                (MANIFEST, None),
                &both,
                vec![
                    named("bag/data/good_\u{E9}.txt", 0, Some(SECRET), GOOD),
                    named(SECRET, 0, Some(CAFE), EVIL),
                ],
            ),
            finding: "Error | data/caf\u{E9}.txt | A different program can read the path data/secret.txt for this entry.",
        },
        Tampered {
            name: "a stored path that is the root folder",
            file: hidden("/"),
            finding: "Error | data/caf\u{E9}.txt | A different program can read the path / for this entry.",
        },
        Tampered {
            name: "a stored path that is empty",
            file: hidden(""),
            finding: "Error | data/caf\u{E9}.txt | A different program can read the path (no path) for this entry.",
        },
        Tampered {
            name: "a stored path that is the folder of the bag",
            file: hidden("bag/"),
            finding: "Error | data/caf\u{E9}.txt | A different program can read the path bag/ for this entry.",
        },
        Tampered {
            name: "a stored path that is not in the folder of the bag",
            file: hidden("outside.txt"),
            finding: "Error | data/caf\u{E9}.txt | A different program can read the path outside.txt for this entry.",
        },
        Tampered {
            name: "a stored path of the manifest",
            file: bag(
                "bag/",
                ("bag/m_\u{E9}.txt", Some(MANIFEST)),
                &[(CAFE, EVIL)],
                vec![named(MANIFEST, 0, Some(CAFE), EVIL)],
            ),
            finding: "Error | data/caf\u{E9}.txt | A different program can read the path manifest-sha256.txt for this entry.",
        },
        Tampered {
            name: "a field with a path that is not in the folder of the bag",
            file: bag(
                "bag/",
                (MANIFEST, None),
                &[(SECRET, GOOD)],
                vec![named(
                    SECRET,
                    UTF8_NAME,
                    Some("outside/caf\u{E9}.txt"),
                    GOOD,
                )],
            ),
            finding: "Error | data/secret.txt | A different program can read the path outside/caf\u{E9}.txt for this entry.",
        },
    ]
}

/// A program that reads each name as UTF-8, or each name as code page 437,
/// writes the two files to one path.
fn encodings() -> Vec<Tampered> {
    // The UTF-8 bytes of `é` are these two characters in code page 437.
    const CAFE_437: &str = "bag/data/caf\u{251C}\u{2310}.txt";
    let files = [(CAFE, GOOD), (CAFE_437, EVIL)];
    vec![
        Tampered {
            name: "a path in code page 437 that is a different file in UTF-8",
            file: bag(
                "bag/",
                (MANIFEST, None),
                &files,
                vec![
                    named(b"bag/data/caf\x82.txt", 0, None, GOOD),
                    named(CAFE, 0, None, EVIL),
                ],
            ),
            finding: "Error | data/caf\u{251C}\u{2310}.txt | A different program can read the path data/caf\u{E9}.txt for this entry.",
        },
        Tampered {
            name: "a path in UTF-8 that is a different file in code page 437",
            file: bag(
                "bag/",
                (MANIFEST, None),
                &files,
                vec![
                    named(CAFE, UTF8_NAME, None, GOOD),
                    named(CAFE_437, UTF8_NAME, None, EVIL),
                ],
            ),
            finding: "Error | data/caf\u{E9}.txt | A different program can read the path data/caf\u{251C}\u{2310}.txt for this entry.",
        },
    ]
}

fn roots() -> Vec<Tampered> {
    let files = [(SECRET, GOOD)];
    vec![
        Tampered {
            name: "a folder with the path of the root folder",
            file: bag(
                "bag/",
                (MANIFEST, None),
                &files,
                vec![named(SECRET, 0, None, GOOD), named("/", 0, None, b"")],
            ),
            finding: "Error | / | The path goes out of the bag.",
        },
        Tampered {
            name: "a bag in the root folder",
            file: bag(
                "/",
                ("/manifest-sha256.txt", None),
                &files,
                vec![named("/data/secret.txt", 0, None, GOOD)],
            ),
            finding: "Error | data/secret.txt | The path goes out of the bag.",
        },
    ]
}

pub(crate) fn cases() -> Vec<Tampered> {
    let mut cases = fields();
    cases.extend(names_that_are_not_ascii());
    cases.extend(encodings());
    cases.extend(roots());
    cases
}
