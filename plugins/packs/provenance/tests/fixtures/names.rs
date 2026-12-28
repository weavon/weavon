//! Bags with an entry that has more than one name, or a wrong name.

use provenance::digest::Algorithm;
use weavon_plugin_kit::testing::{RawFile, raw_zip};

use super::archive::{FILE, GNU_LONG_NAME, PAX, pax, raw_pax, tar, tar_entry, with_header};
use super::tampered::{Tampered, bag_files, bag_tar, borrowed};

pub(crate) const UTF8_NAME: u16 = 1 << 11;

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

/// The manifest has the name that the plugin reads. A different program can read
/// the second name.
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
                    named(CAFE, 0, Some(CAFE), GOOD),
                    named(CAFE_437, UTF8_NAME, None, EVIL),
                ],
            ),
            finding: "Error | data/caf\u{251C}\u{2310}.txt | The archive has more than one entry with this path.",
        },
        Tampered {
            name: "a path in UTF-8 whose local header has no flag for UTF-8",
            file: bag("bag/", (MANIFEST, None), &files, {
                let mut file = named(CAFE, UTF8_NAME, None, GOOD);
                file.local_flags = Some(0);
                vec![file, named(CAFE_437, UTF8_NAME, None, EVIL)]
            }),
            finding: "Error | data/caf\u{E9}.txt | A different program can read the path data/caf\u{251C}\u{2310}.txt for this entry.",
        },
        Tampered {
            name: "a path in code page 437 whose local header has the flag for UTF-8",
            file: bag("bag/", (MANIFEST, None), &[(CAFE_437, GOOD)], {
                let mut file = named(CAFE, 0, None, GOOD);
                file.local_flags = Some(UTF8_NAME);
                vec![file]
            }),
            finding: "Error | data/caf\u{251C}\u{2310}.txt | A different program can read the path data/caf\u{E9}.txt for this entry.",
        },
    ]
}

/// The manifest has the path with the replacement character of the wrong byte.
fn names_that_are_not_utf8() -> Vec<Tampered> {
    const RAW: &[u8] = b"bag/data/\xFF.txt";
    const REPLACED: &str = "bag/data/\u{FFFD}.txt";
    const FINDING: &str = "Error | data/\u{FFFD}.txt | The path is not UTF-8.";
    let files = [(REPLACED, GOOD)];
    let manifest = |file: (String, Vec<u8>)| {
        let (path, bytes) = file;
        let line = format!("{}  data/\u{FFFD}.txt\n", Algorithm::Sha256.digest(GOOD));
        let is_manifest = path == MANIFEST;
        (
            path,
            if is_manifest {
                line.into_bytes()
            } else {
                bytes
            },
        )
    };
    let start = |more: &[Vec<u8>]| {
        let files = bag_files().into_iter();
        let files = files.filter(|(path, _)| path == "bag/bagit.txt" || path == MANIFEST);
        let files: Vec<_> = files.map(manifest).collect();
        tar(&borrowed(&files), more)
    };
    let short = tar_entry(FILE, "bag/data/x.txt", GOOD.len(), GOOD);
    let (prefix, name) = RAW.split_at(8);
    let in_prefix = tar_entry(FILE, "x.txt", GOOD.len(), GOOD);
    vec![
        Tampered {
            name: "a path that is not UTF-8 with the flag for UTF-8",
            file: bag(
                "bag/",
                (MANIFEST, None),
                &files,
                vec![named(RAW, UTF8_NAME, None, GOOD)],
            ),
            finding: FINDING,
        },
        Tampered {
            name: "a path that is not UTF-8 in a tar header",
            file: start(&[with_header(short.clone(), 0, RAW)]),
            finding: FINDING,
        },
        Tampered {
            name: "a prefix that is not UTF-8 in a tar header",
            file: start(&[with_header(
                with_header(in_prefix, 0, &name[1..]),
                345,
                prefix,
            )]),
            finding: FINDING,
        },
        Tampered {
            name: "a path that is not UTF-8 in a pax record",
            file: start(&[raw_pax(PAX, &[b"path=", RAW].concat()), short.clone()]),
            finding: FINDING,
        },
        Tampered {
            name: "a long GNU path that is not UTF-8",
            file: start(&[tar_entry(GNU_LONG_NAME, "x", RAW.len(), RAW), short]),
            finding: FINDING,
        },
    ]
}

/// The entry `path` with a prefix. The first five bytes of `magic` are `ustar`,
/// or the header is older than the prefix.
fn with_prefix(magic: &[u8; 8], prefix: &str, path: &str) -> Vec<u8> {
    let entry = tar_entry(FILE, path, EVIL.len(), EVIL);
    with_header(with_header(entry, 257, magic), 345, prefix.as_bytes())
}

/// Some programs read the prefix of each header, and other programs read it only
/// in a header with the POSIX magic.
fn prefixes() -> Vec<Tampered> {
    const GNU: &[u8; 8] = b"ustar  \0";
    const OLD: &[u8; 8] = &[0; 8];
    let mut root = bag_files();
    for (path, _) in &mut root {
        *path = path.replacen("bag/", "", 1);
    }
    let in_root = |more| tar(&borrowed(&root), &[more]);
    vec![
        Tampered {
            name: "a GNU header whose prefix gives the path of a payload file",
            file: in_root(with_prefix(GNU, "data", "a.txt")),
            finding: "Error | a.txt | A different program can read the path data/a.txt for this entry.",
        },
        Tampered {
            name: "a GNU header whose prefix goes out of the bag",
            file: bag_tar(&[with_prefix(GNU, "../..", "b.txt")]),
            finding: "Error | b.txt | A different program can read the path ../../b.txt for this entry.",
        },
        Tampered {
            name: "an old header whose prefix gives the path of a payload file",
            file: in_root(with_prefix(OLD, "data", "a.txt")),
            finding: "Error | a.txt | A different program can read the path data/a.txt for this entry.",
        },
        Tampered {
            name: "a long GNU path and a header with a prefix",
            file: bag_tar(&[
                tar_entry(GNU_LONG_NAME, "x", 5, b"b.txt"),
                with_prefix(GNU, "../..", "b.txt"),
            ]),
            finding: "Error | b.txt | A different program can read the path ../../b.txt for this entry.",
        },
    ]
}

/// A program that does not know pax records or long GNU names reads the path of
/// the header.
fn header_paths() -> Vec<Tampered> {
    let long = |kind: u8, header: &str| {
        let mut files = bag_files();
        let good = Algorithm::Sha256.digest(GOOD);
        for (path, bytes) in &mut files {
            if path == MANIFEST {
                bytes.extend(format!("{good}  data/good.txt\n").into_bytes());
            }
        }
        files.retain(|(path, _)| path != "bag/bag-info.txt");
        let name = "bag/data/good.txt";
        let first = match kind {
            PAX => pax(PAX, &format!("path={name}")),
            _ => tar_entry(kind, "x", name.len(), name.as_bytes()),
        };
        tar(
            &borrowed(&files),
            &[first, tar_entry(FILE, header, GOOD.len(), GOOD)],
        )
    };
    vec![
        Tampered {
            name: "a pax path and a header path out of the bag",
            file: long(PAX, "../../evil.txt"),
            finding: "Error | data/good.txt | A different program can read the path ../../evil.txt for this entry.",
        },
        Tampered {
            name: "a pax path and an absolute header path",
            file: long(PAX, "/evil.txt"),
            finding: "Error | data/good.txt | A different program can read the path /evil.txt for this entry.",
        },
        Tampered {
            name: "a pax path and the header path of a payload file",
            file: long(PAX, "bag/data/a.txt"),
            finding: "Error | data/good.txt | A different program can read the path data/a.txt for this entry.",
        },
        Tampered {
            name: "a pax path and a different spelling of the path of a payload file",
            file: long(PAX, "./bag//data/a.txt"),
            finding: "Error | data/good.txt | A different program can read the path ./bag//data/a.txt for this entry.",
        },
        Tampered {
            name: "a pax path and the header path of the manifest",
            file: long(PAX, MANIFEST),
            finding: "Error | data/good.txt | A different program can read the path manifest-sha256.txt for this entry.",
        },
        Tampered {
            name: "a long GNU path and a header path out of the bag",
            file: long(GNU_LONG_NAME, "../../evil.txt"),
            finding: "Error | data/good.txt | A different program can read the path ../../evil.txt for this entry.",
        },
        Tampered {
            name: "a long GNU path and the header path of a payload file",
            file: long(GNU_LONG_NAME, "bag/data/a.txt"),
            finding: "Error | data/good.txt | A different program can read the path data/a.txt for this entry.",
        },
    ]
}

fn roots() -> Vec<Tampered> {
    let files = [(SECRET, GOOD)];
    let home = bag_files().into_iter();
    let home: Vec<_> = home
        .map(|(path, bytes)| (format!("~{path}"), bytes))
        .collect();
    vec![
        Tampered {
            name: "a bag in the home folder of a user",
            file: tar(&borrowed(&home), &[]),
            finding: "Error | data/a.txt | The path goes out of the bag.",
        },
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
        Tampered {
            name: "a bag in the home folder",
            file: bag(
                "~/",
                ("~/manifest-sha256.txt", None),
                &files,
                vec![named("~/data/secret.txt", 0, None, GOOD)],
            ),
            finding: "Error | data/secret.txt | The path goes out of the bag.",
        },
    ]
}

pub(crate) fn cases() -> Vec<Tampered> {
    let mut cases = fields();
    cases.extend(names_that_are_not_ascii());
    cases.extend(encodings());
    cases.extend(names_that_are_not_utf8());
    cases.extend(prefixes());
    cases.extend(header_paths());
    cases.extend(roots());
    cases
}
