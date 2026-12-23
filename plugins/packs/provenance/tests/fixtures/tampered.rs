//! Files with a changed or wrong part, and the finding that each one must have.

use provenance::bagit::{BagBuilder, Payload};
use provenance::c2pa::Exclusion;
use provenance::c2pa::cbor::{self, Value};
use provenance::digest::Algorithm;
use weavon_plugin_kit::testing::{RawFile, raw_zip};

use super::archive::{
    FILE, FOLDER, PAX, gzip, pax, tar, tar_entry, with_attributes, with_unix_mode,
    without_last_name, zip,
};
use super::credential::{
    Draft, actions, change_box, data_hash, embedded, range, sized, store, superbox,
};
use super::signed;
use super::{
    LABEL, LATER_LABEL, covered, image_data, jpeg, media, open_ended, pdf, png, sidecar, signer,
    tiff, with_store,
};

pub(crate) const FORGED: &str = "c2pa.forgery";
const ACTIONS: &str = "c2pa.actions.v2";
const HASH: &str = "c2pa.hash.data";

pub(crate) struct Tampered {
    pub(crate) name: &'static str,
    pub(crate) file: Vec<u8>,
    pub(crate) finding: &'static str,
}

pub(crate) fn cases() -> Vec<Tampered> {
    let mut cases = bags();
    cases.extend(bag_paths());
    cases.extend(bag_archives());
    cases.extend(bag_names());
    cases.extend(bag_manifests());
    cases.extend(credentials());
    cases.extend(containers());
    cases.extend(hidden_data());
    cases.extend(signatures());
    cases.extend(salts());
    cases.extend(removals());
    cases
}

pub(crate) fn bag_files() -> Vec<(String, Vec<u8>)> {
    let payload = Payload {
        path: "a.txt",
        bytes: b"note",
    };
    let bag = BagBuilder {
        name: "bag",
        info: Vec::new(),
        algorithms: vec![Algorithm::Sha256],
        payload: vec![payload],
    };
    let mut files = bag.files().expect("the bag builds");
    files.remove("tagmanifest-sha256.txt");
    let files = files.into_iter();
    files
        .map(|(path, bytes)| (format!("bag/{path}"), bytes))
        .collect()
}

pub(crate) fn borrowed(files: &[(String, Vec<u8>)]) -> Vec<(&str, &[u8])> {
    let files = files.iter();
    files
        .map(|(path, bytes)| (path.as_str(), bytes.as_slice()))
        .collect()
}

/// A bag with one more file. The ZIP writer refuses a path that is not safe,
/// so it gets a different path of the same length first.
fn bag_zip(path: &str) -> Vec<u8> {
    let files = bag_files();
    let mut files = borrowed(&files);
    let safe = "#".repeat(path.len());
    files.push((&safe, b"more"));
    let mut archive = zip(&files);
    for at in 0..archive.len() - path.len() {
        if archive[at..].starts_with(safe.as_bytes()) {
            archive[at..at + path.len()].copy_from_slice(path.as_bytes());
        }
    }
    archive
}

fn root_files() -> Vec<(String, Vec<u8>)> {
    let files = bag_files().into_iter();
    files
        .map(|(path, bytes)| (path.replacen("bag/", "", 1), bytes))
        .collect()
}

fn zip_with(mut files: Vec<(String, Vec<u8>)>, path: &str, bytes: &[u8]) -> Vec<u8> {
    files.push((path.to_owned(), bytes.to_vec()));
    zip(&borrowed(&files))
}

pub(crate) fn bag_tar(more: &[Vec<u8>]) -> Vec<u8> {
    tar(&borrowed(&bag_files()), more)
}

fn bags() -> Vec<Tampered> {
    let link = |kind, path| bag_tar(&[tar_entry(kind, path, 0, b"")]);
    let mut shadowed = bag_files();
    shadowed.insert(0, ("bag/data/a.txt".into(), b"fake".to_vec()));
    let mut wrong_size = bag_files();
    wrong_size.push((
        "bag/fetch.txt".into(),
        b"https://example.org/a 4 data/a.txt\n".to_vec(),
    ));
    for (path, bytes) in &mut wrong_size {
        if path == "bag/bag-info.txt" {
            *bytes = b"Payload-Oxum: 9.9\n".to_vec();
        }
    }
    let zero = [
        pax(PAX, "path=bag/data/b\0.txt"),
        tar_entry(FILE, "b", 4, b"more"),
    ];
    vec![
        Tampered {
            name: "a file above the folder of the archive",
            file: bag_zip("../b.txt"),
            finding: "Error | ../b.txt | The path goes out of the bag.",
        },
        Tampered {
            name: "a file with an absolute path",
            file: bag_tar(&[tar_entry(FILE, "/etc/b.txt", 4, b"more")]),
            finding: "Error | /etc/b.txt | The path goes out of the bag.",
        },
        Tampered {
            name: "a folder above the folder of the archive",
            file: bag_tar(&[tar_entry(b'5', "bag/../../b/", 0, b"")]),
            finding: "Error | ../../b/ | The path goes out of the bag.",
        },
        Tampered {
            name: "a path with a backslash",
            file: bag_zip("other\\b.txt"),
            finding: "Error | other\\b.txt | The path has a backslash.",
        },
        Tampered {
            name: "a path with a zero byte",
            file: bag_tar(&zero),
            finding: "Error | data/b\0.txt | The path has a zero byte.",
        },
        Tampered {
            name: "a symbolic link in the payload",
            file: link(b'2', "bag/data/b.txt"),
            finding: "Error | data/b.txt | A bag cannot have a link.",
        },
        Tampered {
            name: "a hard link that is not in the folder of the bag",
            file: link(b'1', "b.txt"),
            finding: "Error | b.txt | A bag cannot have a link.",
        },
        Tampered {
            name: "a device in the payload",
            file: link(b'3', "bag/data/b"),
            finding: "Error | data/b | The entry is not a file or a folder.",
        },
        Tampered {
            name: "a pipe in the payload",
            file: link(b'6', "bag/data/b"),
            finding: "Error | data/b | The entry is not a file or a folder.",
        },
        Tampered {
            name: "a file that replaces an earlier file",
            file: tar(&borrowed(&shadowed), &[]),
            finding: "Error | data/a.txt | The archive has more than one entry with this path.",
        },
        Tampered {
            name: "a file with a different spelling of its path",
            file: bag_zip("bag/./data//a.txt"),
            finding: "Error | ./data//a.txt | The archive has more than one entry with this path.",
        },
        Tampered {
            name: "a wrong payload size and a list of files that are in the bag",
            file: zip(&borrowed(&wrong_size)),
            finding: "Error | Payload-Oxum | The value is 9.9, and the payload has 4.1.",
        },
    ]
}

fn bag_paths() -> Vec<Tampered> {
    let with = |kind, path| bag_tar(&[tar_entry(kind, path, 4, b"more")]);
    let mut wrong_size = bag_files();
    wrong_size.retain(|(path, _)| path != "bag/bag-info.txt");
    wrong_size.push(("bag/./bag-info.txt".into(), b"Payload-Oxum: 9.9\n".to_vec()));
    vec![
        Tampered {
            name: "a payload file with a dot in its path, in a ZIP archive",
            file: bag_zip("bag/./data/b.txt"),
            finding: "Error | ./data/b.txt | A part of the path is empty or is a dot.",
        },
        Tampered {
            name: "a payload file with a dot in its path, in a tar archive",
            file: with(FILE, "bag/./data/b.txt"),
            finding: "Error | ./data/b.txt | A part of the path is empty or is a dot.",
        },
        Tampered {
            name: "a payload file with two dots at the start of its path",
            file: with(FILE, "././bag/data/b.txt"),
            finding: "Error | ./bag/data/b.txt | A part of the path is empty or is a dot.",
        },
        Tampered {
            name: "a file with two slashes in its path",
            file: with(FILE, "bag/notes//b.txt"),
            finding: "Error | notes//b.txt | A part of the path is empty or is a dot.",
        },
        Tampered {
            name: "a file with a slash at the end of its path",
            file: with(FILE, "bag/notes/"),
            finding: "Error | notes/ | A part of the path is empty or is a dot.",
        },
        Tampered {
            name: "a file with the path of the folder of the bag",
            file: with(FILE, "bag/"),
            finding: "Error | (no path) | The path of the file is empty.",
        },
        Tampered {
            name: "a file with the path of the folder of the archive",
            file: tar(
                &borrowed(&root_files()),
                &[tar_entry(FILE, "./", 4, b"more")],
            ),
            finding: "Error | (no path) | The path of the file is empty.",
        },
        Tampered {
            name: "a file with no name in a tar archive",
            file: tar(&borrowed(&root_files()), &[tar_entry(FILE, "", 4, b"more")]),
            finding: "Error | (no path) | The path of the file is empty.",
        },
        Tampered {
            name: "a file with no name in a ZIP archive",
            file: without_last_name(zip_with(root_files(), "#", b"more")),
            finding: "Error | (no path) | The path of the file is empty.",
        },
        Tampered {
            name: "a file with the path of a folder",
            file: with(FILE, "bag/data"),
            finding: "Error | data/a.txt | A file has the path of a folder of this entry.",
        },
        Tampered {
            name: "a folder with a dot in its path",
            file: bag_tar(&[tar_entry(FOLDER, "bag/./data/b/", 0, b"")]),
            finding: "Error | ./data/b/ | A part of the path is empty or is a dot.",
        },
        Tampered {
            name: "a payload size in a file with a dot in its path",
            file: tar(&borrowed(&wrong_size), &[]),
            finding: "Error | ./bag-info.txt | A part of the path is empty or is a dot.",
        },
    ]
}

fn bag_archives() -> Vec<Tampered> {
    let with_mode = |path, mode| with_unix_mode(bag_zip(path), path, mode);
    let empty_with_mode = |path, mode| with_unix_mode(zip_with(bag_files(), path, b""), path, mode);
    let hidden = || tar_entry(FILE, "bag/data/b.txt", 4, b"more");
    let all = bag_tar(&[hidden()]);
    let first_member = bag_tar(&[]).len() - 1_024;
    let sparse = [
        pax(PAX, "GNU.sparse.name=bag/data/b.txt"),
        tar_entry(FILE, "bag/b.txt", 4, b"more"),
    ];
    vec![
        Tampered {
            name: "a symbolic link in a ZIP archive",
            file: with_mode("bag/b.txt", 0o120_777),
            finding: "Error | b.txt | A bag cannot have a link.",
        },
        Tampered {
            name: "a symbolic link that is not in the folder of the bag, in a ZIP archive",
            file: with_mode("b.txt", 0o120_777),
            finding: "Error | b.txt | A bag cannot have a link.",
        },
        Tampered {
            name: "a pipe in a ZIP archive",
            file: with_mode("bag/b.txt", 0o010_644),
            finding: "Error | b.txt | The entry is not a file or a folder.",
        },
        Tampered {
            name: "a device in a ZIP archive",
            file: with_mode("bag/b.txt", 0o060_644),
            finding: "Error | b.txt | The entry is not a file or a folder.",
        },
        Tampered {
            name: "a folder with data and with no slash in a ZIP archive",
            file: with_mode("bag/b", 0o040_755),
            finding: "Error | b | The entry is not a file or a folder.",
        },
        Tampered {
            name: "a folder with no slash in a ZIP archive",
            file: empty_with_mode("bag/data/b", 0o040_755),
            finding: "Error | data/b | The entry is not a file or a folder.",
        },
        Tampered {
            name: "a folder of MS-DOS with no slash in a ZIP archive",
            file: with_attributes(bag_zip("bag/b"), "bag/b", 0x10),
            finding: "Error | b | The entry is not a file or a folder.",
        },
        Tampered {
            name: "a file with a slash in a ZIP archive",
            file: empty_with_mode("bag/data/b/", 0o100_644),
            finding: "Error | data/b/ | The entry is not a file or a folder.",
        },
        Tampered {
            name: "a folder with data in a ZIP archive",
            file: bag_zip("bag/data/b/"),
            finding: "Error | data/b/ | The entry is not a file or a folder.",
        },
        Tampered {
            name: "a folder with data in a tar archive",
            file: bag_tar(&[tar_entry(FOLDER, "bag/data/b/", 1_024, &hidden())]),
            finding: "Error | data/b/ | The entry is not a file or a folder.",
        },
        Tampered {
            name: "a file with a different name for GNU tar",
            file: bag_tar(&sparse),
            finding: "Error | b.txt | The entry is not a file or a folder.",
        },
        Tampered {
            name: "a payload file in the second part of a compressed archive",
            file: [gzip(&all[..first_member]), gzip(&all[first_member..])].concat(),
            finding: "Error | data/b.txt | The SHA-256 manifest does not name the file.",
        },
    ]
}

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

fn bag_names() -> Vec<Tampered> {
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

fn bag_manifests() -> Vec<Tampered> {
    let with_copy = |name: &str, copy: &str| {
        let mut files = bag_files();
        let digest = Algorithm::Sha256.digest(&files[0].1);
        let tags = format!("{digest}  {}\n", files[0].0.replacen("bag/", "", 1));
        files.push(("bag/tagmanifest-sha256.txt".into(), tags.into_bytes()));
        let known = files.iter().find(|(path, _)| path == name);
        let bytes = known.expect("the bag has the manifest").1.clone();
        zip_with(files, copy, &bytes)
    };
    vec![
        Tampered {
            name: "a second manifest with a different spelling of its algorithm",
            file: with_copy("bag/manifest-sha256.txt", "bag/manifest-sha-256.txt"),
            finding: "Error | manifest-sha256.txt | The bag has another manifest for SHA-256.",
        },
        Tampered {
            name: "a second tag manifest with a different spelling of its algorithm",
            file: with_copy("bag/tagmanifest-sha256.txt", "bag/tagmanifest-SHA256.txt"),
            finding: "Error | tagmanifest-sha256.txt | The bag has another manifest for SHA-256.",
        },
    ]
}

fn image<'b>(drafts: impl Fn(Value) -> Vec<Draft<'b>>) -> Vec<u8> {
    embedded(png, |file, place| {
        let exclusions = Value::Array(vec![range(place.start, place.len)]);
        store(&drafts(data_hash(&covered(file, &[place]), exclusions)))
    })
}

fn draft(hash: Value) -> Draft<'static> {
    Draft {
        label: LABEL,
        named: vec![(ACTIONS, actions("c2pa.created")), (HASH, hash)],
        other: Vec::new(),
        removed: Vec::new(),
        claim: Vec::new(),
    }
}

fn with_field(hash: Value, name: &str, value: Value) -> Value {
    let Value::Map(mut entries) = hash else {
        return hash;
    };
    entries.retain(|(key, _)| key.as_text() != Some(name));
    entries.push((name.into(), value));
    Value::Map(entries)
}

fn credentials() -> Vec<Tampered> {
    let forged = |label| vec![(label, actions(FORGED))];
    let mut changed = with_store(&signer(), png);
    let action = b"c2pa.created";
    let at = changed
        .windows(action.len())
        .position(|part| part == action);
    let at = at.expect("the file has the action");
    changed[at..at + action.len()].copy_from_slice(FORGED.as_bytes());
    let longer = |embed: fn(&[u8]) -> (Vec<u8>, _)| {
        with_store(&signer(), move |store| {
            let (mut file, mut place): (Vec<u8>, provenance::c2pa::Exclusion) = embed(store);
            let end = (place.start + place.len) as usize;
            file.splice(end..end, *b"%more");
            place.len += 5;
            (file, place)
        })
    };
    let two_ranges = embedded(png, |file, place| {
        let last = provenance::c2pa::Exclusion {
            start: file.len() as u64 - 4,
            len: 4,
        };
        let exclusions = [place, last].map(|place| range(place.start, place.len));
        let hash = data_hash(
            &covered(file, &[place, last]),
            Value::Array(exclusions.to_vec()),
        );
        store(&[draft(hash)])
    });
    vec![
        Tampered {
            name: "a second assertion with the label of the first one",
            file: image(|hash| {
                vec![Draft {
                    other: forged(ACTIONS),
                    ..draft(hash)
                }]
            }),
            finding: "Error | c2pa.actions.v2 | The manifest has more than one assertion with this label.",
        },
        Tampered {
            name: "an assertion that the claim does not name",
            file: image(|hash| {
                vec![Draft {
                    other: forged("c2pa.actions"),
                    ..draft(hash)
                }]
            }),
            finding: "Error | c2pa.actions | The claim does not name the assertion.",
        },
        Tampered {
            name: "an assertion with a changed action",
            file: changed,
            finding: "Error | c2pa.actions.v2 | The digest does not match the assertion.",
        },
        Tampered {
            name: "a digest that does not cover the end of the image",
            file: two_ranges,
            finding: "Error | c2pa.hash.data | The digest does not cover 4 bytes that are not the manifest store.",
        },
        Tampered {
            name: "a digest that does not cover the bytes after a segment",
            file: longer(|store| jpeg(store, 400)),
            finding: "Error | c2pa.hash.data | The digest does not cover 5 bytes that are not the manifest store.",
        },
        Tampered {
            name: "a digest that does not cover the bytes after an object",
            file: longer(pdf),
            finding: "Error | c2pa.hash.data | The digest does not cover 5 bytes that are not the manifest store.",
        },
        Tampered {
            name: "a digest that does not cover the end of a chunk",
            file: with_store(&signer(), |store| png(&[store, b"%more"].concat())),
            finding: "Error | c2pa.hash.data | The digest does not cover 5 bytes that are not the manifest store.",
        },
        Tampered {
            name: "a digest that does not cover the end of a segment",
            file: with_store(&signer(), |store| jpeg(&[store, b"%more"].concat(), 400)),
            finding: "Error | c2pa.hash.data | The digest does not cover 5 bytes that are not the manifest store.",
        },
        Tampered {
            name: "exclusions that are a text",
            file: image(|hash| vec![draft(with_field(hash, "exclusions", "NOT_AN_ARRAY".into()))]),
            finding: "Error | c2pa.hash.data | The exclusions are not valid.",
        },
        Tampered {
            name: "a digest of the file with an unknown algorithm",
            file: image(|hash| vec![draft(with_field(hash, "alg", "sha9".into()))]),
            finding: "Not checked | c2pa.hash.data | The plugin does not know the algorithm of the digest.",
        },
        Tampered {
            name: "digests of the assertions with an unknown algorithm",
            file: image(|hash| {
                vec![Draft {
                    claim: vec![("alg", "sha9".into())],
                    ..draft(hash)
                }]
            }),
            finding: "Not checked | c2pa.actions.v2 | The plugin does not know the algorithm sha9.",
        },
        Tampered {
            name: "a claim that names an assertion two times",
            file: image(|hash| {
                let url = "self#jumbf=c2pa.assertions/c2pa.actions.v2";
                let reference = Value::map([("url", url.into())]);
                vec![Draft {
                    claim: vec![("gathered_assertions", Value::Array(vec![reference]))],
                    ..draft(hash)
                }]
            }),
            finding: "Error | c2pa.actions.v2 | The claim names the assertion more than one time.",
        },
        Tampered {
            name: "a list of removed assertions that is a text",
            file: image(|hash| {
                vec![Draft {
                    claim: vec![("redacted_assertions", "NOT_AN_ARRAY".into())],
                    ..draft(hash)
                }]
            }),
            finding: "Error | urn:c2pa:8a1f4a3c-6d0e-4b57-9a55-0c5a3f5f1d20 | The field redacted_assertions is not a list.",
        },
        Tampered {
            name: "two manifests with the same label",
            file: image(|hash| vec![draft(hash.clone()), draft(hash)]),
            finding: "Error | urn:c2pa:8a1f4a3c-6d0e-4b57-9a55-0c5a3f5f1d20 | The store has more than one manifest with this label.",
        },
    ]
}

type Embed = fn(&[u8]) -> (Vec<u8>, Exclusion);

fn containers() -> Vec<Tampered> {
    let rest = |embed: Embed| {
        let file = with_store(&signer(), |store| {
            let (file, place) = embed(store);
            let len = file.len() as u64 - place.start;
            (file, Exclusion { len, ..place })
        });
        let mut file = open_ended(file);
        let last = file.len() - 1;
        file[last] ^= 1;
        file
    };
    let inner = |embed: Embed| {
        open_ended(with_store(&signer(), |store| {
            embed(&[store, &image_data()].concat())
        }))
    };
    vec![
        Tampered {
            name: "a digest that does not cover the data of a video",
            file: rest(media),
            finding: "Error | c2pa.hash.data | The digest does not cover 13 bytes that are not the manifest store.",
        },
        Tampered {
            name: "a digest that does not cover the data of a TIFF image",
            file: rest(tiff),
            finding: "Error | c2pa.hash.data | The digest does not cover 13 bytes that are not the manifest store.",
        },
        Tampered {
            name: "the data of a video in the box of the store",
            file: inner(media),
            finding: "Error | c2pa | C2PA does not permit the content mdat in this box.",
        },
        Tampered {
            name: "the data of a TIFF image in the tag of the store",
            file: inner(tiff),
            finding: "Error | c2pa | C2PA does not permit the content mdat in this box.",
        },
        Tampered {
            name: "image data in the PDF object of the store",
            file: inner(pdf),
            finding: "Error | c2pa | C2PA does not permit the content mdat in this box.",
        },
    ]
}

pub(crate) fn signed_with(part: usize, value: Value) -> Vec<u8> {
    let change = |content: &[u8]| {
        let (description, data) = content.split_at(content[3].into());
        let Ok(Value::Tag(tag, message)) = cbor::parse(&data[8..]) else {
            return Vec::new();
        };
        let mut parts = message.items().to_vec();
        parts[part] = value.clone();
        let message = Value::Tag(tag, Box::new(Value::Array(parts)));
        [description, &sized(b"cbor", &message.to_bytes())].concat()
    };
    with_store(&signer(), |store| {
        png(&change_box(store, "c2pa.signature", &change))
    })
}

fn hidden_data() -> Vec<Tampered> {
    let changed = |label: &str, change: &dyn Fn(&[u8]) -> Vec<u8>| {
        with_store(&signer(), |store| png(&change_box(store, label, change)))
    };
    let with =
        |label: &str, more: Vec<u8>| changed(label, &|content| [content, more.as_slice()].concat());
    let described = |content: &[u8], flags: u8, more: &[u8]| {
        let (description, rest) = content.split_at(content[3].into());
        let (kind, label) = (&description[8..24], &description[25..]);
        let description = sized(b"jumd", &[kind, &[flags], label, more].concat());
        [description, rest.to_vec()].concat()
    };
    let stamps = |token: Value| {
        let token = Value::map([("val", token)]);
        let tokens = Value::map([("tstTokens", Value::Array(vec![token]))]);
        Value::map([("sigTst2", tokens)])
    };
    let other = superbox(b"test", "org.example.box", &image_data());
    vec![
        Tampered {
            name: "image data in a manifest",
            file: with(LABEL, image_data()),
            finding: "Error | urn:c2pa:8a1f4a3c-6d0e-4b57-9a55-0c5a3f5f1d20 | C2PA does not permit the content mdat in this box.",
        },
        Tampered {
            name: "image data in the list of assertions",
            file: with("c2pa.assertions", image_data()),
            finding: "Error | c2pa.assertions | C2PA does not permit the content mdat in this box.",
        },
        Tampered {
            name: "image data in the box of the claim",
            file: with("c2pa.claim.v2", image_data()),
            finding: "Error | c2pa.claim.v2 | C2PA does not permit the content mdat in this box.",
        },
        Tampered {
            name: "a second message in the box of the signature",
            file: with("c2pa.signature", sized(b"cbor", b"more")),
            finding: "Error | c2pa.signature | C2PA does not permit the content cbor in this box.",
        },
        Tampered {
            name: "data after the label of the store",
            file: changed("c2pa", &|content| described(content, 3, &[b'x'; 100])),
            finding: "Error | c2pa | C2PA does not permit the content jumd in this box.",
        },
        Tampered {
            name: "a short text after the label of the store",
            file: changed("c2pa", &|content| described(content, 3, b"more")),
            finding: "Error | c2pa | C2PA does not permit the content jumd in this box.",
        },
        Tampered {
            name: "zeros after the label of the store",
            file: changed("c2pa", &|content| described(content, 3, &[0; 8])),
            finding: "Error | c2pa | C2PA does not permit the content jumd in this box.",
        },
        Tampered {
            name: "a box after the label of the store that no flag names",
            file: changed("c2pa", &|content| {
                described(content, 3, &sized(b"c2sh", &[7; 16]))
            }),
            finding: "Error | c2pa | C2PA does not permit the content jumd in this box.",
        },
        Tampered {
            name: "a private box of the store that is not a salt",
            file: changed("c2pa", &|content| {
                described(content, 0x13, &sized(b"evil", &[7; 16]))
            }),
            finding: "Error | c2pa | C2PA does not permit the content jumd in this box.",
        },
        Tampered {
            name: "a salt of the store that is too long",
            file: changed("c2pa", &|content| {
                described(content, 0x13, &sized(b"c2sh", &[7; 48]))
            }),
            finding: "Error | c2pa | C2PA does not permit the content jumd in this box.",
        },
        Tampered {
            name: "data after the salt of the store",
            file: changed("c2pa", &|content| {
                described(
                    content,
                    0x13,
                    &[&sized(b"c2sh", &[7; 16])[..], b"more"].concat(),
                )
            }),
            finding: "Error | c2pa | C2PA does not permit the content jumd in this box.",
        },
        Tampered {
            name: "an unknown flag of the store",
            file: changed("c2pa", &|content| described(content, 0x83, b"")),
            finding: "Error | c2pa | C2PA does not permit the content jumd in this box.",
        },
        Tampered {
            name: "an ID and a digest in the description of the store",
            file: changed("c2pa", &|content| described(content, 0x0F, &[7; 36])),
            finding: "Not checked | c2pa | The plugin does not check the ID and the digest in the description of this box.",
        },
        Tampered {
            name: "data in the padding of the signature",
            file: signed_with(1, Value::map([("pad", Value::Bytes(b"more".to_vec()))])),
            finding: "Error | urn:c2pa:8a1f4a3c-6d0e-4b57-9a55-0c5a3f5f1d20 | The signature message has data that C2PA does not permit.",
        },
        Tampered {
            name: "data in the place of the claim in the signature",
            file: signed_with(2, Value::Bytes(b"more".to_vec())),
            finding: "Error | urn:c2pa:8a1f4a3c-6d0e-4b57-9a55-0c5a3f5f1d20 | The signature message has data that C2PA does not permit.",
        },
        Tampered {
            name: "an unknown key in the header of the signature",
            file: signed_with(1, Value::map([("pad3", Value::Bytes(FORGED.into()))])),
            finding: "Error | urn:c2pa:8a1f4a3c-6d0e-4b57-9a55-0c5a3f5f1d20 | The signature message has data that C2PA does not permit.",
        },
        Tampered {
            name: "an integer key in the header of the signature",
            file: signed_with(1, Value::Map(vec![(Value::Int(1), Value::Int(-7))])),
            finding: "Error | urn:c2pa:8a1f4a3c-6d0e-4b57-9a55-0c5a3f5f1d20 | The signature message has data that C2PA does not permit.",
        },
        Tampered {
            name: "a header of the signature that is a byte string",
            file: signed_with(1, Value::Bytes(FORGED.into())),
            finding: "Error | urn:c2pa:8a1f4a3c-6d0e-4b57-9a55-0c5a3f5f1d20 | The signature message has data that C2PA does not permit.",
        },
        Tampered {
            name: "a header of the signature that is a list",
            file: signed_with(1, Value::Array(vec![FORGED.into()])),
            finding: "Error | urn:c2pa:8a1f4a3c-6d0e-4b57-9a55-0c5a3f5f1d20 | The signature message has data that C2PA does not permit.",
        },
        Tampered {
            name: "a second list of certificates in the signature",
            file: signed_with(1, Value::map([("x5chain", Value::Bytes(FORGED.into()))])),
            finding: "Error | urn:c2pa:8a1f4a3c-6d0e-4b57-9a55-0c5a3f5f1d20 | The signature message has data that C2PA does not permit.",
        },
        Tampered {
            name: "a time stamp that is a text",
            file: signed_with(1, Value::map([("sigTst2", FORGED.into())])),
            finding: "Error | urn:c2pa:8a1f4a3c-6d0e-4b57-9a55-0c5a3f5f1d20 | The signature message has data that C2PA does not permit.",
        },
        Tampered {
            name: "a time stamp with no time",
            file: signed_with(1, stamps(FORGED.into())),
            finding: "Error | urn:c2pa:8a1f4a3c-6d0e-4b57-9a55-0c5a3f5f1d20 | The signature message has data that C2PA does not permit.",
        },
        Tampered {
            name: "a time of an old program that is a text",
            file: signed_with(1, Value::map([("temp_signing_time", FORGED.into())])),
            finding: "Error | urn:c2pa:8a1f4a3c-6d0e-4b57-9a55-0c5a3f5f1d20 | The signature message has data that C2PA does not permit.",
        },
        Tampered {
            name: "a result of a certificate check that is not in DER",
            file: signed_with(
                1,
                Value::map([(
                    "rVals",
                    Value::map([("ocspVals", Value::Array(vec![Value::Bytes(FORGED.into())]))]),
                )]),
            ),
            finding: "Error | urn:c2pa:8a1f4a3c-6d0e-4b57-9a55-0c5a3f5f1d20 | The signature message has data that C2PA does not permit.",
        },
        Tampered {
            name: "a box after the store",
            file: [sidecar(), sized(b"evil", b"more")].concat(),
            finding: "Error | Manifest store | C2PA does not permit the content evil in this box.",
        },
        Tampered {
            name: "a box of an unknown type after the store",
            file: [
                sidecar(),
                superbox(b"evil", "org.example.box", &image_data()),
            ]
            .concat(),
            finding: "Not checked | org.example.box | The plugin does not check this box.",
        },
        Tampered {
            name: "a box of an unknown type in the store",
            file: with("c2pa", other.clone()),
            finding: "Not checked | org.example.box | The plugin does not check this box.",
        },
        Tampered {
            name: "a box of an unknown type in a manifest",
            file: with(LABEL, other),
            finding: "Not checked | org.example.box | The plugin does not check this box.",
        },
    ]
}

fn signatures() -> Vec<Tampered> {
    let case = |finding: &'static str| {
        move |(name, header)| Tampered {
            name,
            file: signed_with(1, header),
            finding,
        }
    };
    let wrong = signed::wrong_headers().into_iter().map(case(
        "Error | urn:c2pa:8a1f4a3c-6d0e-4b57-9a55-0c5a3f5f1d20 | The signature message has data that C2PA does not permit.",
    ));
    let two_times = signed::two_times().into_iter().map(case(
        "Error | urn:c2pa:8a1f4a3c-6d0e-4b57-9a55-0c5a3f5f1d20 | The signature has more than one time stamp, so its time is not known.",
    ));
    let claim = |name, claim| Tampered {
        name,
        file: signed_with(2, claim),
        finding: "Error | urn:c2pa:8a1f4a3c-6d0e-4b57-9a55-0c5a3f5f1d20 | The signature message has data that C2PA does not permit.",
    };
    let mut cases = vec![
        claim(
            "zeros in the place of the claim in the signature",
            Value::Bytes(vec![0; 64]),
        ),
        claim(
            "no value in the place of the claim in the signature",
            Value::Bytes(Vec::new()),
        ),
    ];
    cases.extend(wrong.chain(two_times));
    cases
}

/// A digest covers the salt of an assertion. No digest covers the salt of the
/// other boxes.
fn salts() -> Vec<Tampered> {
    let with_salt = |label: &str| {
        let change = |content: &[u8]| {
            let (description, rest) = content.split_at(content[3].into());
            let (kind, label) = (&description[8..24], &description[25..]);
            let salted = [kind, &[0x13], label, &signed::salt()].concat();
            [sized(b"jumd", &salted), rest.to_vec()].concat()
        };
        with_store(&signer(), |store| png(&change_box(store, label, &change)))
    };
    let earlier = superbox(b"c2pa", "c2pa", &sized(b"evil", b"more"));
    vec![
        Tampered {
            name: "a salt of the store",
            file: with_salt("c2pa"),
            finding: "Error | c2pa | No digest covers the salt of this box.",
        },
        Tampered {
            name: "a salt of a manifest",
            file: with_salt(LABEL),
            finding: "Error | urn:c2pa:8a1f4a3c-6d0e-4b57-9a55-0c5a3f5f1d20 | No digest covers the salt of this box.",
        },
        Tampered {
            name: "a salt of the list of assertions",
            file: with_salt("c2pa.assertions"),
            finding: "Error | c2pa.assertions | No digest covers the salt of this box.",
        },
        Tampered {
            name: "a salt of the claim",
            file: with_salt("c2pa.claim.v2"),
            finding: "Error | c2pa.claim.v2 | No digest covers the salt of this box.",
        },
        Tampered {
            name: "a salt of the signature",
            file: with_salt("c2pa.signature"),
            finding: "Error | c2pa.signature | No digest covers the salt of this box.",
        },
        Tampered {
            name: "an earlier store with a box that C2PA does not permit",
            file: [earlier, sidecar()].concat(),
            finding: "Error | c2pa | C2PA does not permit the content evil in this box.",
        },
        Tampered {
            name: "an earlier store before the store of a sidecar file",
            file: sidecar().repeat(2),
            finding: "Error | Manifest store | The file has 2 manifest stores. The plugin reads the last one.",
        },
    ]
}

fn address(label: &str, assertion: &str) -> Value {
    Value::Text(format!(
        "self#jumbf=/c2pa/{label}/c2pa.assertions/{assertion}"
    ))
}

pub(crate) fn removal(owner: usize, missing: &'static str, remover: usize) -> Vec<u8> {
    let labels = [LABEL, LATER_LABEL];
    image(|hash| {
        let drafts = labels.into_iter().enumerate().map(|(number, label)| {
            let mut draft = draft(hash.clone());
            draft.label = label;
            let note = Value::map([("note", "text".into())]);
            draft.named.push(("org.example.note", note));
            if number == owner {
                draft.removed = vec![missing];
            }
            if number == remover {
                let removed = Value::Array(vec![address(labels[owner], missing)]);
                draft.claim = vec![("redacted_assertions", removed)];
            }
            draft
        });
        drafts.collect()
    })
}

fn removals() -> Vec<Tampered> {
    vec![
        Tampered {
            name: "a manifest that removes its own assertion",
            file: removal(1, "org.example.note", 1),
            finding: "Error | org.example.note | The manifest does not have the assertion.",
        },
        Tampered {
            name: "a manifest that removes an assertion of a later manifest",
            file: removal(1, "org.example.note", 0),
            finding: "Error | org.example.note | The manifest does not have the assertion.",
        },
        Tampered {
            name: "a manifest that removes the actions of an earlier manifest",
            file: removal(0, ACTIONS, 1),
            finding: "Error | c2pa.actions.v2 | The manifest does not have the assertion.",
        },
        Tampered {
            name: "a claim that removes an assertion that it cannot remove",
            file: removal(0, HASH, 1),
            finding: "Error | self#jumbf=/c2pa/urn:c2pa:8a1f4a3c-6d0e-4b57-9a55-0c5a3f5f1d20/c2pa.assertions/c2pa.hash.data | The claim cannot remove this assertion.",
        },
    ]
}
