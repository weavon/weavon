use weavon_archive::zip::ArchiveWriter;
use weavon_plugin_kit::testing::{RawFile, raw_zip};
use weavon_plugin_sdk::{Failure, Input, Output, run_on_bytes};

use super::fixtures::archive::{
    FILE, FOLDER, GNU_LONG_NAME, PAX, gzip, pax, tar, tar_entry, with_header, with_unix_mode, zip,
    zip64,
};
use super::fixtures::headers::{self, DATA_DESCRIPTOR, bag_of, with_local};
use super::fixtures::names::UTF8_NAME;
use super::fixtures::tampered::{bag_files, borrowed};
use super::fixtures::{BAG, BAG_TAR};
use super::{convert, fact, findings};
use crate::bagit::{BagBuilder, Check, Payload, Report, Summary, verify};
use crate::digest::{Algorithm, Budget, Digest};

fn builder(payload: Vec<Payload<'static>>) -> BagBuilder<'static> {
    BagBuilder {
        name: "bag",
        info: vec![("Contact-Name", "Zoë Müller")],
        algorithms: Algorithm::ALL.to_vec(),
        payload,
    }
}

fn note() -> Payload<'static> {
    Payload {
        path: "a/note 100%.txt",
        bytes: b"note",
    }
}

/// Writes a bag of one file, and changes the files with `change` first.
fn changed_bag(change: impl FnOnce(&mut std::collections::BTreeMap<String, Vec<u8>>)) -> Vec<u8> {
    let mut bag = builder(vec![note()]);
    bag.algorithms = vec![Algorithm::Sha256];
    let mut files = bag.files().expect("the bag builds");
    files.remove("tagmanifest-sha256.txt");
    change(&mut files);
    let mut archive = ArchiveWriter::new();
    for (path, bytes) in files {
        let path = format!("bag/{path}");
        archive
            .write_deflated(&path, &bytes)
            .expect("the file fits");
    }
    archive.finish().expect("the archive ends")
}

fn changed(change: impl FnOnce(&mut std::collections::BTreeMap<String, Vec<u8>>)) -> String {
    convert(&changed_bag(change))
}

#[test]
fn damaged_archive_entry_is_not_a_digest_mismatch() {
    let mut crc = flate2::Crc::new();
    crc.update(b"note");
    let crc = crc.sum().to_le_bytes();
    let mut bag = changed_bag(|_| {});
    let places: Vec<usize> = (0..bag.len() - 4)
        .filter(|&at| bag[at..at + 4] == crc)
        .collect();
    assert!(!places.is_empty());
    for at in places {
        bag[at] ^= 1;
    }
    let found = findings(&convert(&bag));
    assert_eq!(
        found,
        "Error | data/a/note 100%.txt | The plugin cannot read the file from the archive."
    );
}

fn verified(file: &'static [u8], budget: fn(&Input) -> Budget) -> Report {
    use std::cell::{Cell, RefCell};
    type ForInput = fn(&Input) -> Budget;
    thread_local!(static REPORT: RefCell<Option<Report>> = const { RefCell::new(None) });
    thread_local!(static BUDGET: Cell<Option<ForInput>> = const { Cell::new(None) });
    fn run(input: &Input, _: &mut Output) -> Result<(), Failure> {
        let mut budget = BUDGET.take().ok_or(Failure::Input)?(input);
        REPORT.set(Some(verify(input, &mut budget)?));
        Ok(())
    }
    BUDGET.set(Some(budget));
    assert_eq!(run_on_bytes(run, file).status, 0);
    REPORT.take().expect("the bag has a report")
}

#[test]
fn bag_of_the_reference_program_is_valid_in_each_archive() {
    let outline = convert(BAG);
    let start = "meta title: Matter 12\npara: The bag is valid. Each digest matches.\n";
    assert!(outline.starts_with(start), "{outline}");
    let files = "\
td: `data/notes/café 100%.txt` | 8 | SHA-512 matches, SHA-256 matches
td: `data/report.txt` | 480 | SHA-512 matches, SHA-256 matches
";
    assert!(outline.contains(files), "{outline}");
    assert_eq!(fact(&outline, "Payload"), Some("2 files, 488 bytes"));
    assert_eq!(convert(BAG_TAR), outline);
    assert_eq!(convert(&zip64(BAG)), outline);
}

#[test]
fn bag_with_the_folders_and_the_modes_of_an_archive_program_is_valid() {
    let files = bag_files();
    let folder = |path: &str| tar_entry(FOLDER, path, 0, b"");
    let start = |root: &str| {
        let mut files = files.clone();
        for (path, _) in &mut files {
            *path = path.replacen("bag/", "./", 1);
        }
        [folder(root), folder("./data/"), tar(&borrowed(&files), &[])].concat()
    };
    let whole = tar(&borrowed(&files), &[folder("bag/data/")]);
    let (first, second) = whole.split_at(1_024);
    let mut with_folder = borrowed(&files);
    with_folder.push(("bag/data/", b""));
    let mut modes = zip(&with_folder);
    for (path, mode) in [("bag/bagit.txt", 0o100_644), ("bag/data/", 0o040_755)] {
        modes = with_unix_mode(modes, path, mode);
    }
    let archives = [
        ("the folder ./", start("./")),
        ("the folder .", start(".")),
        ("Unix modes", modes),
        ("two members", [gzip(first), gzip(second)].concat()),
        ("a zero at the end", [gzip(&whole), vec![0; 512]].concat()),
    ];
    for (name, archive) in archives {
        let outline = convert(&archive);
        assert!(outline.contains("The bag is valid."), "{name}: {outline}");
        assert_eq!(findings(&outline), "", "{name}");
    }
}

#[test]
fn name_that_is_not_ascii_can_have_a_field_with_the_same_name_in_utf8() {
    let files = [
        ("bagit.txt", &b"BagIt-Version: 1.0\n"[..]),
        ("notes/caf\u{E9}.txt", b"note"),
    ];
    // The byte 0x82 is `é` in code page 437, and the name is UTF-8 with bit 11.
    let old = b"notes/caf\x82.txt";
    let names = [
        (old.to_vec(), 0),
        (files[1].0.into(), UTF8_NAME),
        (old.to_vec(), UTF8_NAME),
    ];
    let outlines = names.map(|(name, flags)| {
        let mut file = RawFile::stored(name, files[1].1);
        file.flags = flags;
        file.extra = file.unicode_path(files[1].0);
        file.local_extra.clone_from(&file.extra);
        convert(&raw_zip(&[RawFile::stored(files[0].0, files[0].1), file]))
    });
    let expected = convert(&zip(&files));
    assert_eq!(outlines[0], expected);
    assert_eq!(outlines[1], expected);
    let error = "Error | notes/caf\u{FFFD}.txt | The path is not UTF-8.";
    assert!(findings(&outlines[2]).contains(error), "{}", outlines[2]);
    assert!(!findings(&expected).contains("different program"));
}

fn assert_no_finding(name: &str, archive: &[u8]) {
    let outline = convert(archive);
    assert!(outline.contains("The bag is valid."), "{name}: {outline}");
    assert_eq!(findings(&outline), "", "{name}");
}

#[test]
fn names_in_code_page_437_that_differ_in_one_letter_can_have_unicode_paths() {
    let digest = Algorithm::Sha256.digest(b"note");
    let lines = format!("{digest}  data/\u{E9}.txt\n{digest}  data/\u{E2}.txt\n");
    let version = b"BagIt-Version: 1.0\nTag-File-Character-Encoding: UTF-8\n";
    let old = |raw: &[u8], path: &str| {
        let mut file = RawFile::stored(raw, b"note");
        file.extra = file.unicode_path(path);
        file.local_extra.clone_from(&file.extra);
        file
    };
    let bag = raw_zip(&[
        RawFile::stored("bag/bagit.txt", version),
        RawFile::stored("bag/manifest-sha256.txt", lines.as_bytes()),
        old(b"bag/data/\x82.txt", "bag/data/\u{E9}.txt"),
        old(b"bag/data/\x83.txt", "bag/data/\u{E2}.txt"),
    ]);
    assert_no_finding("two names", &bag);
}

#[test]
fn zip_entry_can_have_its_sizes_in_a_data_descriptor_or_a_zip64_field() {
    let zip = |local_flags: u16| {
        headers::bag_zip(|file| {
            file.flags = local_flags;
            file.local_flags = Some(local_flags);
        })
    };
    let bags = [
        ("no change", zip(0)),
        ("a data descriptor", zip(DATA_DESCRIPTOR)),
        (
            "a data descriptor and zeros",
            with_local(zip(DATA_DESCRIPTOR), headers::CRC, &[0; 12]),
        ),
        ("a ZIP64 field", headers::with_wide_sizes([4, 4])),
    ];
    for (name, bag) in bags {
        assert_no_finding(name, &bag);
    }
}

#[test]
fn tar_entry_can_have_its_size_in_a_pax_record() {
    let bag = bag_of(&["data/a.txt"], |path| {
        let path = format!("bag/{path}");
        vec![pax(PAX, "size=4"), tar_entry(FILE, &path, 4, b"note")]
    });
    assert_no_finding("one size", &bag);
}

/// An archive program that writes a long path, or a path that is not ASCII,
/// puts a short form of the path in the header.
#[test]
fn tar_header_can_have_a_short_form_of_a_long_path() {
    let folder = format!("data/{}", "k".repeat(90));
    let in_folder = ["a.txt", "b.txt"].map(|name| format!("{folder}/{name}"));
    let long = ["", "-2"].map(|end| format!("data/{}{end}.txt", "n".repeat(120)));
    let accents = format!("data/{}.txt", "\u{E9}".repeat(70));
    let paths = [&in_folder[0], &in_folder[1], &long[0], &long[1], &accents];
    let paths = paths.map(String::as_str);
    let entry = |header: &[u8]| {
        let entry = tar_entry(FILE, "", 4, b"note");
        with_header(entry, 0, &header[..header.len().min(100)])
    };
    let full = |path: &str| format!("bag/{path}");
    let gnu_name = |path: &str| tar_entry(GNU_LONG_NAME, "x", path.len(), path.as_bytes());
    let gnu = bag_of(&paths, |path| {
        let path = full(path);
        let folder = full(&folder) + "/";
        let folder = [gnu_name(&folder), tar_entry(FOLDER, &folder[..100], 0, b"")];
        let file = [gnu_name(&path), entry(path.as_bytes())];
        if path.ends_with("k/a.txt") {
            [folder, file].concat()
        } else {
            file.to_vec()
        }
    });
    assert_no_finding("GNU names", &gnu);
    let ascii = bag_of(&["data/caf\u{E9}.txt", "data/caf\u{E8}.txt"], |path| {
        let path = full(path);
        let header = path.replace(|letter: char| !letter.is_ascii(), "?");
        vec![pax(PAX, &format!("path={path}")), entry(header.as_bytes())]
    });
    assert_no_finding("question marks", &ascii);
    let middle = bag_of(&long.each_ref().map(String::as_str), |path| {
        let header = format!("{}.txt", "n".repeat(94));
        let entry = with_header(entry(header.as_bytes()), 345, b"bag/data");
        vec![pax(PAX, &format!("path={}", full(path))), entry]
    });
    assert_no_finding("no end of the name", &middle);
    let in_long_folder = bag_of(&in_folder.each_ref().map(String::as_str), |path| {
        let path = full(path);
        let file = vec![pax(PAX, &format!("path={path}")), entry(path.as_bytes())];
        if path.ends_with("k/a.txt") {
            let folder = tar_entry(FOLDER, &(full(&folder) + "/"), 0, b"");
            [vec![folder], file].concat()
        } else {
            file
        }
    });
    assert_no_finding("two files in a long folder", &in_long_folder);
    let hidden = format!("data/{}/.hidden", "h".repeat(89));
    let hidden = bag_of(&[&hidden], |path| {
        let path = full(path);
        vec![pax(PAX, &format!("path={path}")), entry(path.as_bytes())]
    });
    assert_no_finding("a header that ends after a dot", &hidden);
    let accents = format!("data/{}", "\u{E9}".repeat(90));
    let in_accents = bag_of(&[&format!("{accents}/a.txt")], |path| {
        let (folder, path) = (full(&accents) + "/", full(path));
        let ascii = |path: &str| path.replace('\u{E9}', "?");
        vec![
            pax(PAX, &format!("path={folder}")),
            tar_entry(FOLDER, &ascii(&folder), 0, b""),
            pax(PAX, &format!("path={path}")),
            entry(ascii(&path).as_bytes()),
        ]
    });
    assert_no_finding("a long folder that is not ASCII", &in_accents);
    for letter in ["\u{E9}", "\u{FFFD}"] {
        let folder = format!("data/z/{}", letter.repeat(45));
        let in_cut_letter = bag_of(&[&format!("{folder}/a.txt")], |path| {
            let (folder, path) = (full(&folder) + "/", full(path));
            let cut = |kind: u8, size: usize, path: &str| {
                let entry = tar_entry(kind, "", size, &b"note"[..size]);
                with_header(entry, 0, &path.as_bytes()[..100])
            };
            vec![
                gnu_name(&folder),
                cut(FOLDER, 0, &folder),
                gnu_name(&path),
                cut(FILE, 4, &path),
            ]
        });
        assert_no_finding("a header that ends in a letter", &in_cut_letter);
    }
    let folder = format!("data/{}", "w".repeat(91));
    let without_slash = bag_of(&[&format!("{folder}/a.txt")], |path| {
        let (folder, path) = (full(&folder) + "/", full(path));
        vec![
            pax(PAX, &format!("path={folder}")),
            tar_entry(FOLDER, &folder[..100], 0, b""),
            pax(PAX, &format!("path={path}")),
            entry(path.as_bytes()),
        ]
    });
    assert_no_finding("a folder with no slash in its header", &without_slash);
}

/// A program can write only full letters, or remove the slash or the dot at the end
/// of the name.
#[test]
fn tar_header_can_have_a_long_path_without_its_last_bytes() {
    let cases = [
        (99, "/", ["\u{E9}.txt", "\u{E8}.txt"]),
        (98, "/", ["\u{4E2D}.txt", "\u{4E3D}.txt"]),
        (97, "/", ["\u{1F600}.txt", "\u{1F601}.txt"]),
        (99, "", ["a.txt", "b.txt"]),
        (98, "", [".a", ".b"]),
    ];
    for (len, end, names) in cases {
        let folder = format!("data/{}", "n".repeat(len - "bag/data/".len() - end.len()));
        let header = format!("bag/{folder}{end}");
        assert_eq!(header.len(), len);
        let paths = names.map(|name| format!("{folder}/{name}"));
        let bag = bag_of(&paths.each_ref().map(String::as_str), |path| {
            let path = format!("path=bag/{path}");
            vec![pax(PAX, &path), tar_entry(FILE, &header, 4, b"note")]
        });
        assert_no_finding(&format!("{len} bytes before {}", names[0]), &bag);
    }
}

/// The names of the files in one long folder start with letters of different
/// lengths. So one header ends at the folder, and a different header has the start
/// of a name or a full name.
#[test]
fn tar_headers_of_one_long_folder_can_have_different_lengths() {
    let cases = [
        ("/", 99, "/", ["\u{4E2D}.txt", "b.txt"], "/b"),
        ("/", 98, "/", ["\u{4E2D}.txt", "\u{E9}.txt"], "/\u{E9}"),
        ("/", 97, "/", ["\u{1F600}.txt", "b.txt"], "/b.t"),
        ("no slash", 99, "", ["\u{4E2D}.txt", "b.txt"], "/b"),
        ("a full name", 99, "/", ["\u{4E2D}.txt", "b"], "/b"),
    ];
    for (name, len, end, names, start) in cases {
        let folder = format!("data/{}", "n".repeat(len - "bag/data//".len()));
        let paths = names.map(|name| format!("{folder}/{name}"));
        let bag = bag_of(&paths.each_ref().map(String::as_str), |path| {
            let is_cut = path == paths[0];
            let header = format!("bag/{folder}{}", if is_cut { end } else { start });
            let entry = tar_entry(FILE, &header, 4, b"note");
            if header == format!("bag/{path}") {
                vec![entry]
            } else {
                vec![pax(PAX, &format!("path=bag/{path}")), entry]
            }
        });
        assert_no_finding(&format!("{name}, {len} bytes before {}", names[0]), &bag);
    }
}

#[test]
fn tar_header_with_the_path_of_no_other_entry_is_a_warning() {
    let bag = bag_of(&["data/a.txt"], |path| {
        let path = format!("path=bag/{path}");
        vec![pax(PAX, &path), tar_entry(FILE, "PaxHeader", 4, b"note")]
    });
    let outline = convert(&bag);
    assert!(outline.contains("The bag is valid."), "{outline}");
    assert_eq!(
        findings(&outline),
        "Warning | data/a.txt | A different program can read the path PaxHeader for this entry."
    );
}

/// 7-Zip writes a digest of the folder and the start of the name.
#[test]
fn tar_headers_of_two_long_names_can_have_one_path_of_7_zip() {
    let header = format!("@PathCut/_pc_crc32/00FA94B6/{}", "n".repeat(72));
    let long = ["", "-2"].map(|end| format!("data/{}{end}.txt", "n".repeat(120)));
    let bag = bag_of(&long.each_ref().map(String::as_str), |path| {
        let path = format!("path=bag/{path}");
        vec![pax(PAX, &path), tar_entry(FILE, &header, 4, b"note")]
    });
    let outline = convert(&bag);
    assert!(outline.contains("The bag is valid."), "{outline}");
    assert_eq!(findings(&outline).matches("Warning | ").count(), 2);
}

/// 7-Zip gives a long folder and a long file next to it one path.
#[test]
fn tar_headers_of_a_long_folder_and_a_long_file_can_have_one_path() {
    let folder = format!("data/{}", "n".repeat(200));
    let long = [format!("{folder}/a.txt"), format!("{folder}.txt")];
    let header = format!("@PathCut/_pc_crc32/00FA94B6/{}", "n".repeat(72));
    let bag = bag_of(&long.each_ref().map(String::as_str), |path| {
        let record = |path: &str| pax(PAX, &format!("path=bag/{path}"));
        if path.ends_with("/a.txt") {
            vec![
                record(&format!("{folder}/")),
                tar_entry(FOLDER, &header, 0, b""),
                record(path),
                tar_entry(FILE, "@PathCut/_pc_crc32/5540EA68/a.txt", 4, b"note"),
            ]
        } else {
            vec![record(path), tar_entry(FILE, &header, 4, b"note")]
        }
    });
    let outline = convert(&bag);
    assert!(outline.contains("The bag is valid."), "{outline}");
    assert!(!findings(&outline).contains("Error | "), "{outline}");
}

#[test]
fn built_bag_is_valid_with_each_algorithm() {
    let empty = Payload {
        path: "empty.bin",
        bytes: b"",
    };
    let bag = builder(vec![note(), empty]);
    let file = bag.zip().expect("the bag builds");
    assert_eq!(bag.zip().expect("the bag builds"), file);
    let outline = convert(&file);
    assert!(outline.contains("The bag is valid."), "{outline}");
    assert_eq!(fact(&outline, "Payload-Oxum"), Some("4.2"));
    let checks = "td: `data/a/note 100%.txt` | 4 | SHA-512 matches, SHA-384 matches, SHA-256 matches, SHA-1 matches, MD5 matches\n";
    assert!(outline.contains(checks), "{outline}");
}

#[test]
fn builder_refuses_a_bag_that_is_not_portable() {
    let with_path = |path| builder(vec![Payload { path, bytes: b"" }]).files();
    for path in ["../a", "a//b", "/a", "a\\b", "c:a", ""] {
        assert_eq!(with_path(path), Err(Failure::Malformed), "{path}");
    }
    assert_eq!(
        builder(vec![note(), note()]).files(),
        Err(Failure::Malformed)
    );
    let mut bag = builder(vec![note()]);
    bag.info.push(("Note", "a\nb"));
    assert_eq!(bag.files(), Err(Failure::Malformed));
}

#[test]
fn each_change_of_a_bag_has_a_finding() {
    const NOTE: &str = "data/a/note 100%.txt";
    let cases: [(&str, String); 7] = [
        (
            "Error | data/a/note 100%.txt | The SHA-256 digest does not match the file.",
            changed(|files| drop(files.insert(NOTE.into(), b"nota".to_vec()))),
        ),
        (
            "Error | data/a/note 100%.txt | The bag does not have the file.\n\
             Error | Payload-Oxum | The value is 4.1, and the payload has 0.0.",
            changed(|files| drop(files.remove(NOTE))),
        ),
        (
            "Error | data/b.txt | The SHA-256 manifest does not name the file.\n\
             Error | Payload-Oxum | The value is 4.1, and the payload has 5.2.",
            changed(|files| drop(files.insert("data/b.txt".into(), b"b".to_vec()))),
        ),
        (
            "Error | manifest | The bag has no payload manifest.",
            changed(|files| drop(files.remove("manifest-sha256.txt"))),
        ),
        (
            "Not checked | manifest-blake3.txt | The plugin does not know the algorithm blake3.",
            changed(|files| drop(files.insert("manifest-blake3.txt".into(), Vec::new()))),
        ),
        (
            "Error | bagit.txt | The file has no Tag-File-Character-Encoding.",
            changed(|files| drop(files.insert("bagit.txt".into(), b"BagIt-Version: 1.0".to_vec()))),
        ),
        (
            "Error | data/../x | The path goes out of the bag.\n\
             Error | data/../x | The bag does not have the file.",
            changed(|files| {
                let line = format!("{}  data/../x\n", Algorithm::Sha256.digest(b""));
                let manifest = files.get_mut("manifest-sha256.txt");
                manifest.expect("the manifest").extend(line.into_bytes());
            }),
        ),
    ];
    for (expected, outline) in cases {
        assert_eq!(findings(&outline), expected);
    }
}

#[test]
fn file_to_fetch_is_not_an_error() {
    let outline = changed(|files| {
        files.remove("data/a/note 100%.txt");
        files.remove("bag-info.txt");
        let line = "https://example.org/note 4 data/a/note 100\u{25}25.txt\n";
        files.insert("fetch.txt".into(), line.as_bytes().to_vec());
    });
    assert!(
        outline.contains("the plugin did not check each digest"),
        "{outline}"
    );
    let row = "td: `data/a/note 100%.txt` | 4 | `https://example.org/note`";
    assert!(outline.ends_with(row), "{outline}");
}

#[test]
fn payload_size_waits_only_for_a_file_that_the_bag_does_not_have() {
    const NOTE: &str = "data/a/note 100%.txt";
    let fetch = b"https://example.org/note 4 data/a/note 100%25.txt\n";
    let outline = changed(|files| {
        files.insert("fetch.txt".into(), fetch.to_vec());
    });
    assert!(outline.contains("The bag is valid."), "{outline}");
    let outline = changed(|files| {
        files.insert("fetch.txt".into(), fetch.to_vec());
        files.remove(NOTE);
    });
    assert_eq!(
        findings(&outline),
        "Not checked | data/a/note 100%.txt | The file is in fetch.txt and not in the bag.\n\
         Not checked | Payload-Oxum | The bag does not have each payload file."
    );
}

#[test]
fn archive_can_have_folders_and_files_that_are_not_in_the_bag() {
    let bag = builder(vec![note()]).files().expect("the bag builds");
    let files: Vec<(String, Vec<u8>)> = bag
        .into_iter()
        .map(|(path, bytes)| (format!("my~bag/{path}"), bytes))
        .collect();
    let files: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(path, bytes)| (path.as_str(), bytes.as_slice()))
        .collect();
    let folder = tar_entry(b'5', "my~bag/data/", 0, b"");
    let other = tar_entry(b'0', "other/a.txt", 4, b"more");
    let outline = convert(&tar(&files, &[folder.clone(), folder, other]));
    assert!(outline.contains("The bag is valid."), "{outline}");
    assert_eq!(
        findings(&outline),
        "Warning | my~bag/ | The archive has 1 file that is not in the folder of the bag."
    );
}

#[test]
fn budget_leaves_a_digest_unchecked_and_does_not_hide_it() {
    let large = Payload {
        path: "large.bin",
        bytes: &[7; 300_000],
    };
    let bag = builder(vec![note(), large]).zip().expect("the bag builds");
    let bag: &'static [u8] = bag.leak();
    assert_eq!(
        verified(bag, |_| Budget::unlimited()).summary(),
        Summary::Valid
    );
    let report = verified(bag, Budget::plugin);
    assert_eq!(report.summary(), Summary::NotFullyChecked);
    let first = |file: usize| report.payload[file].checks[0];
    assert_eq!(first(0), (Algorithm::Sha512, Check::Match));
    assert_eq!(first(1), (Algorithm::Sha512, Check::NotChecked));
}

#[test]
fn single_manifest_gives_its_digests() {
    let digest = Algorithm::Sha256.digest(b"abc");
    let text = format!("{digest}  data/a%0Ab.txt\n{digest} *data/50%25.txt\r\n");
    let outline = convert(text.as_bytes());
    let rows = format!("td: `data/a\nb.txt` | `{digest}`\ntd: `data/50%.txt` | `{digest}`");
    assert!(outline.ends_with(&rows), "{outline}");
    assert_eq!(fact(&outline, "Algorithm"), Some("SHA-256"));
}

#[test]
fn digests_match_the_published_examples() {
    // RFC 1321, appendix A.5, and the FIPS 180-4 examples of NIST.
    let cases = [
        (Algorithm::Md5, "900150983cd24fb0d6963f7d28e17f72"),
        (Algorithm::Sha1, "a9993e364706816aba3e25717850c26c9cd0d89d"),
        (
            Algorithm::Sha256,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        ),
    ];
    for (algorithm, expected) in cases {
        assert_eq!(algorithm.digest(b"abc").to_string(), expected);
        assert_eq!(
            Digest::from_hex(&expected.to_uppercase()),
            Some(algorithm.digest(b"abc"))
        );
    }
    let long = b"12345678901234567890123456789012345678901234567890123456789012345678901234567890";
    let digest = Algorithm::Md5.digest(long).to_string();
    assert_eq!(digest, "57edf4a22be3c955ac49da2e2107b67a");
}

#[test]
fn compressed_archive_above_the_cap_is_a_limit() {
    use std::io::Write as _;
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let zeros = vec![0; (4 << 20) + 1];
    encoder.write_all(&zeros).expect("the data fits");
    let file = encoder.finish().expect("the data ends");
    let run = run_on_bytes(crate::run, &file);
    assert_eq!(run.status, Failure::Limit.status());
}
