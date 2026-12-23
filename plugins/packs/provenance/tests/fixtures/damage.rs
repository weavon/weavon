use provenance::c2pa::cbor::{self, Value};
use provenance::digest::Algorithm;
use weavon_plugin_kit::testing::{EmptyBlock, RawFile, raw_zip, zip_with_blocks};
use weavon_plugin_sdk::Failure;

use super::archive::{FILE, FOLDER, GLOBAL_PAX, PAX, gzip, pax, tar, tar_entry, zip};
use super::credential::{change_box, range, sized, superbox};
use super::der::certificate;
use super::names::UTF8_NAME;
use super::signed::wrong_messages;
use super::tampered::{bag_files, bag_tar, borrowed};
use super::{
    BAG_TAR, DAT, JPEG, METS, PDF, PNG, complete_files, file_type, image_data, jpeg, media,
    provenance_box, sidecar, tiff, tiff_directories,
};

const SUCCESS: i32 = 0;
const UNKNOWN: i32 = Failure::UnknownFormat.status();
const MALFORMED: i32 = Failure::Malformed.status();
const LIMIT: i32 = Failure::Limit.status();

pub(crate) type Case = (&'static str, Vec<u8>, i32);

fn claim(content: &[u8]) -> Vec<u8> {
    let len = content.len() as u32 + 8;
    let data = [&len.to_be_bytes()[..], b"cbor", content].concat();
    let manifest = superbox(b"c2ma", "urn:x", &superbox(b"c2cl", "c2pa.claim", &data));
    superbox(b"c2pa", "c2pa", &manifest)
}

pub(crate) fn cases() -> Vec<Case> {
    [
        text_cases(),
        bag_cases(),
        long_bag_cases(),
        credential_cases(),
        long_credential_cases(),
    ]
    .concat()
}

fn text_cases() -> Vec<Case> {
    let text = |text: &str| text.as_bytes().to_vec();
    let digest = Algorithm::Md5.digest(b"");
    vec![
        ("no byte", Vec::new(), UNKNOWN),
        ("a text", text("text"), UNKNOWN),
        ("a table with commas", text("a,b,c,d\n1,2,3,4\n"), UNKNOWN),
        ("other XML", text("<html/>"), UNKNOWN),
        (
            "an XML document that ends too early",
            METS[..900].to_vec(),
            MALFORMED,
        ),
        (
            "PREMIS with no entity",
            text("<premis version='3.0'/>"),
            MALFORMED,
        ),
        ("METS with no part", text("<mets/>"), SUCCESS),
        (
            "a load file with a field that has no end",
            DAT[..DAT.len() - 4].to_vec(),
            MALFORMED,
        ),
        (
            "a load file with only field names",
            text("þAþ\u{14}þBþ"),
            SUCCESS,
        ),
        ("too many fields", text(&"þAþ\u{14}".repeat(513)), LIMIT),
        (
            "an image list with a wrong line",
            text("A1,V,a.tif,Y,,,\nA2\n"),
            MALFORMED,
        ),
        (
            "an image list with a wrong flag",
            text("A1,V,a.tif,X,,,\n"),
            UNKNOWN,
        ),
        (
            "a manifest with a wrong line",
            format!("{digest} a\nb\n").into_bytes(),
            MALFORMED,
        ),
        ("JSON with other keys", text(r#"{"a": 1}"#), UNKNOWN),
        (
            "JSON that ends too early",
            text(r#"{"events": ["#),
            MALFORMED,
        ),
        (
            "an empty list of events",
            text(r#"{"events": []}"#),
            SUCCESS,
        ),
        ("lists in too many lists", text(&"[".repeat(100_000)), LIMIT),
        (
            "an image list with too many empty lines",
            text(&format!("A1,V,a.tif,Y,,,\n{}", "\n".repeat(400_000))),
            LIMIT,
        ),
        (
            "a manifest with too many empty lines",
            format!("{digest} a\n{}", "\n".repeat(15_000_000)).into_bytes(),
            LIMIT,
        ),
        (
            "a value of a wrong type",
            text(r#"{"action": {"a": [null, 1, true]}, "time": 7}"#),
            SUCCESS,
        ),
    ]
}

const DECLARATION: &[u8] = b"BagIt-Version: 1.0\nTag-File-Character-Encoding: UTF-8\n";

fn long_bag_cases() -> Vec<Case> {
    let bag =
        |name: &str, text: String| zip(&[("bagit.txt", DECLARATION), (name, text.as_bytes())]);
    let zeros = |len: usize| tar_entry(FILE, "bag/data/b", len, &vec![0; len]);
    let folders = |count: usize| {
        let folder = |at| tar_entry(FOLDER, &format!("bag/data/{at}/"), 0, b"");
        bag_tar(&(0..count).map(folder).collect::<Vec<_>>())
    };
    let zip_folders = |count: usize| {
        let mut files = bag_files();
        files.extend((0..count).map(|at| (format!("bag/data/{at}/"), Vec::new())));
        zip(&borrowed(&files))
    };
    let empty_blocks = |block: EmptyBlock, count: usize| {
        let header = [0x1F, 0x8B, 8, 0, 0, 0, 0, 0, 0, 0xFF];
        [&header[..], &block.repeat(count), &[0; 8]].concat()
    };
    let with_comment = |len: usize| {
        const HAS_COMMENT: u8 = 1 << 4;
        let mut header = vec![0x1F, 0x8B, 8, HAS_COMMENT, 0, 0, 0, 0, 0, 0xFF];
        header.resize(header.len() + len, b'a');
        header.push(0);
        [&header[..], &EmptyBlock::Stored.repeat(0), &[0; 8]].concat()
    };
    let mixed_payload = {
        let mut numbers = Numbers::new(0x9E37_79B9_7F4A_7C15);
        let mut bytes: Vec<u8> = (0..95_000).map(|_| numbers.below(256) as u8).collect();
        bytes.resize(2_800_000, 0);
        tar_entry(FILE, "bag/data/b", bytes.len(), &bytes)
    };
    let short_names = |count: usize| {
        let bag = bag_files().into_iter();
        let bag = bag.map(|(path, bytes)| RawFile::stored(path, &bytes));
        let names = (0..count).map(|at| [b"bag/\xE1", format!("{at:06}").as_bytes()].concat());
        let files = bag.chain(names.map(|name| RawFile::stored(name, b"")));
        raw_zip(&files.collect::<Vec<_>>())
    };
    let wrong_text = [0xE1; 60_000];
    let wrong_names = |count: u8, change: fn(&mut RawFile, &[u8])| {
        let names = (0..count).map(|at| {
            let mut file = RawFile::stored([at], b"");
            change(&mut file, &wrong_text);
            file
        });
        let files = names.chain([RawFile::stored("bagit.txt", DECLARATION)]);
        raw_zip(&files.collect::<Vec<_>>())
    };
    let digest = Algorithm::Md5.digest(b"");
    let records = "6 a=b\n".repeat(10_000);
    let records = tar_entry(PAX, "pax", records.len(), records.as_bytes());
    let long_name = |at: usize| {
        let path = format!("bag/{}{at}", "a/".repeat(32_000));
        let name = tar_entry(b'L', "", path.len(), path.as_bytes());
        [name, tar_entry(FILE, "b", 0, b"")].concat()
    };
    let long_paths: Vec<_> = (0..60).map(long_name).collect();
    let line = format!("{digest} data/b\n");
    let spelling = |at| format!("manifest-{}md5.txt", "-".repeat(at));
    let mut manifests = vec![("bagit.txt".to_owned(), DECLARATION.to_vec())];
    manifests.extend((0..60).map(|at| (spelling(at), line.repeat(500).into_bytes())));
    let payload: Vec<_> = (0..300)
        .map(|at| (format!("bag/data/{at}"), vec![b'a'; 100]))
        .collect();
    let payload = [bag_files(), payload].concat();
    let with_blocks = |count: usize| {
        let lines = (0..count).map(|at| format!("{digest} data/{at}\n"));
        let files = (0..count).map(|at| (format!("data/{at}").into(), Vec::new()));
        let files = files.chain([
            (b"bagit.txt".into(), DECLARATION.into()),
            (b"manifest-md5.txt".into(), lines.collect::<String>().into()),
        ]);
        zip_with_blocks(&files.collect::<Vec<_>>(), EmptyBlock::Dynamic)
    };
    let long_names = |byte: u8| {
        let names = (0..30).map(|at| [vec![byte; 4_000], vec![b'0' + at]].concat());
        let files = names.map(|name| (name, Vec::new()));
        let files = files.chain([(b"bagit.txt".into(), DECLARATION.into())]);
        zip_with_blocks(&files.collect::<Vec<_>>(), EmptyBlock::Stored)
    };
    vec![
        (
            "a compressed archive with only zero bytes",
            gzip(&vec![0; (4 << 20) + 1]),
            LIMIT,
        ),
        (
            "a compressed archive with a long file of zero bytes",
            gzip(&bag_tar(&[zeros(3 << 20)])),
            LIMIT,
        ),
        (
            "a compressed archive with stored blocks with no data",
            empty_blocks(EmptyBlock::Stored, 100_000),
            LIMIT,
        ),
        (
            "a compressed archive with dynamic blocks with no data",
            empty_blocks(EmptyBlock::Dynamic, 500),
            LIMIT,
        ),
        (
            "a compressed archive with a comment that is too long",
            with_comment(3_900_000),
            LIMIT,
        ),
        (
            "a compressed archive with a long comment in each part",
            with_comment(38_000).repeat(100),
            LIMIT,
        ),
        (
            "a compressed archive with too many bytes after its end",
            [BAG_TAR, &vec![0; 3_900_000]].concat(),
            LIMIT,
        ),
        (
            "a compressed archive with a long file that has a usual ratio",
            gzip(&bag_tar(&[mixed_payload])),
            LIMIT,
        ),
        (
            "a compressed tar archive with three hundred files",
            gzip(&tar(&borrowed(&payload), &[])),
            SUCCESS,
        ),
        ("a tar archive with too many folders", folders(6_000), LIMIT),
        (
            "a compressed tar archive with too many folders",
            gzip(&folders(6_000)),
            LIMIT,
        ),
        (
            "a ZIP archive with too many folders",
            zip_folders(12_000),
            LIMIT,
        ),
        (
            "a ZIP archive with a dynamic block with no data in each file",
            with_blocks(300),
            SUCCESS,
        ),
        (
            "a ZIP archive with too many short names of code page 437",
            short_names(4_500),
            LIMIT,
        ),
        (
            "a ZIP archive with too many long names of code page 437",
            long_names(0xE1),
            LIMIT,
        ),
        (
            "a ZIP archive with too many long fields that are not UTF-8",
            wrong_names(7, |file, text| file.extra = file.unicode_path(text)),
            LIMIT,
        ),
        (
            "a ZIP archive with too many long names that are not UTF-8",
            wrong_names(3, |file, text| {
                file.flags = UTF8_NAME;
                file.name.extend(text);
            }),
            LIMIT,
        ),
        (
            "a tar archive with too many extended records",
            gzip(&bag_tar(&vec![records; 20])),
            LIMIT,
        ),
        (
            "a tar archive with too many names of links",
            gzip(&bag_tar(&vec![tar_entry(b'K', "a", 0, b""); 6_000])),
            LIMIT,
        ),
        (
            "a tar archive with too many long paths",
            gzip(&bag_tar(&long_paths)),
            LIMIT,
        ),
        (
            "a bag with too many tags",
            bag("bag-info.txt", "a:b\n".repeat(20_000)),
            LIMIT,
        ),
        (
            "a bag with too many lines in one tag",
            bag("bag-info.txt", format!("a:b\n{}", " b\n".repeat(200_000))),
            LIMIT,
        ),
        (
            "a bag with too many empty lines",
            bag("bag-info.txt", "\n".repeat(2_000_000)),
            LIMIT,
        ),
        (
            "a compressed tar archive with too many tags",
            gzip(&bag_tar(&[tar_entry(
                FILE,
                "bag/bag-info.txt",
                80_000,
                "a:b\n".repeat(20_000).as_bytes(),
            )])),
            LIMIT,
        ),
        (
            "a bag with too many files to fetch",
            bag("fetch.txt", "a 1 b\n".repeat(20_000)),
            LIMIT,
        ),
        (
            "a manifest that names one file too many times",
            bag(
                "manifest-md5.txt",
                format!("{digest} bagit.txt\n").repeat(20_000),
            ),
            LIMIT,
        ),
        (
            "a bag with many manifests for one algorithm",
            zip(&borrowed(&manifests)),
            SUCCESS,
        ),
    ]
}

fn bag_cases() -> Vec<Case> {
    let bag = |name: &str, bytes: &[u8]| zip(&[("bagit.txt", DECLARATION), (name, bytes)]);
    let mut files = bag_files();
    files.retain(|(path, _)| !matches!(path.as_str(), "bag/bag-info.txt" | "bag/data/a.txt"));
    let long_file = [
        pax(PAX, "size=4294967300"),
        tar_entry(FILE, "bag/data/a.txt", 4, b"note"),
    ];
    vec![
        ("an archive with no bag", zip(&[("a.txt", b"")]), UNKNOWN),
        (
            "a bag with no other file",
            zip(&[("bagit.txt", b"")]),
            SUCCESS,
        ),
        (
            "a manifest that is not text",
            bag("manifest-md5.txt", &[0xFF, 0xFE]),
            MALFORMED,
        ),
        (
            "a manifest with no digest",
            bag("manifest-md5.txt", b"data/a"),
            MALFORMED,
        ),
        (
            "a tag with no value",
            bag("bag-info.txt", b"Contact-Name"),
            MALFORMED,
        ),
        (
            "a list to fetch with no path",
            bag("fetch.txt", b"http://a 1"),
            MALFORMED,
        ),
        (
            "a compressed archive that ends too early",
            BAG_TAR[..400].to_vec(),
            MALFORMED,
        ),
        (
            "a tar archive that ends before its last file",
            bag_tar(&[tar_entry(FILE, "bag/note.txt", 1 << 20, b"note")]),
            MALFORMED,
        ),
        (
            "a compressed tar archive with a file longer than 32 bits",
            gzip(&tar(&borrowed(&files), &long_file)),
            MALFORMED,
        ),
        (
            "a tar archive with one path for all files",
            bag_tar(&[pax(GLOBAL_PAX, "path=data/b"), long_file[1].clone()]),
            MALFORMED,
        ),
        (
            "a tar archive with two paths for one file",
            bag_tar(&[
                pax(PAX, "path=bag/data/b.txt"),
                tar_entry(b'L', "", 9, b"bag/b.txt"),
                long_file[1].clone(),
            ]),
            MALFORMED,
        ),
        (
            "a tar archive that continues after an empty block",
            bag_tar(&[vec![0; 512], long_file[1].clone()]),
            MALFORMED,
        ),
        (
            "a compressed archive with other data at its end",
            [BAG_TAR, b"more"].concat(),
            MALFORMED,
        ),
        (
            "a compressed archive with too many parts",
            [BAG_TAR.to_vec(), gzip(b"").repeat(1_000)].concat(),
            LIMIT,
        ),
    ]
}

fn long_credential_cases() -> Vec<Case> {
    let store = |claim: &Value, boxes: &[u8]| {
        let claim = superbox(b"c2cl", "c2pa.claim", &sized(b"cbor", &claim.to_bytes()));
        let manifest = superbox(b"c2ma", "urn:x", &[&claim, boxes].concat());
        superbox(b"c2pa", "c2pa", &manifest)
    };
    let list = |kind: &[u8; 4], label: &dyn Fn(usize) -> String, data: &[u8], count: usize| {
        let one = |at| superbox(kind, &label(at), &sized(kind, data));
        let list: Vec<u8> = (0..count).flat_map(one).collect();
        superbox(b"c2as", "c2pa.assertions", &list)
    };
    let number = |at: usize| at.to_string();
    let none = Value::map([]);
    let zeros = |count| Value::Array(vec![Value::Int(0); count]);
    let zeros_in_json = format!("[{}0]", "0,".repeat(16_000)).into_bytes();
    let manifests: Vec<u8> = (0..3_000)
        .flat_map(|at| superbox(b"c2ma", &format!("urn:{at}"), b""))
        .collect();
    let nested = (0..28).fold(zeros(30_000), |key, _| {
        Value::Map(vec![(key, Value::Int(0))])
    });
    let title = |title: String| Value::map([("dc:title", Value::Text(title))]);
    let boxes = (0..20_000).map(|at| superbox(b"test", &number(at), b""));
    let boxes: Vec<u8> = boxes.flatten().collect();
    let long_keys = (0..500).map(|at| format!("{}{at}", "a".repeat(4_000)));
    let long_keys = long_keys.map(|key| (Value::Text(key), Value::Int(0)));
    let claim = |field, items: Vec<Value>| Value::map([(field, Value::Array(items))]);
    let reference = |label: String| {
        const UNKNOWN_ALGORITHM: &str = "test";
        let url = format!("self#jumbf=c2pa.assertions/{label}");
        Value::map([("url", Value::Text(url)), ("alg", UNKNOWN_ALGORITHM.into())])
    };
    let references = (0..12_000).map(|at| reference(number(at))).collect();
    let ranges = (0..12_000).map(|at| range(at * 2, 1));
    let ranges = claim("exclusions", ranges.collect()).to_bytes();
    let digest = "c2pa.hash.data";
    let named = |label: &str| claim("assertions", vec![reference(label.to_owned())]);
    let certificates = Value::Array(vec![Value::Bytes(certificate()); 8_000]);
    let message = Value::Array(vec![
        Value::Bytes(Vec::new()),
        Value::Map(vec![(Value::Int(33), certificates)]),
        Value::Null,
        Value::Bytes(Vec::new()),
    ]);
    let message = sized(b"cbor", &message.to_bytes());
    vec![
        (
            "a store with too many values in its assertions",
            store(
                &none,
                &list(b"cbor", &number, &zeros(60_000).to_bytes(), 10),
            ),
            LIMIT,
        ),
        (
            "a store with too many JSON values in its assertions",
            store(&none, &list(b"json", &number, &zeros_in_json, 10)),
            LIMIT,
        ),
        (
            "a store with too many manifests",
            superbox(b"c2pa", "c2pa", &manifests),
            LIMIT,
        ),
        (
            "a store with too many assertions",
            store(&none, &list(b"cbor", &number, &none.to_bytes(), 7_000)),
            LIMIT,
        ),
        (
            "a claim with too many values in the keys of its keys",
            store(&nested, b""),
            LIMIT,
        ),
        (
            "a claim with too many long keys that have an equal start",
            store(&Value::Map(long_keys.collect()), b""),
            LIMIT,
        ),
        (
            "a claim with too many references",
            store(&claim("assertions", references), b""),
            LIMIT,
        ),
        (
            "a signature with too many certificates",
            store(&none, &superbox(b"c2cs", "c2pa.signature", &message)),
            LIMIT,
        ),
        (
            "a claim with too many words in its title",
            store(&title("a ".repeat(150_000)), b""),
            LIMIT,
        ),
        ("a store with too many other boxes", boxes, LIMIT),
        (
            "a box with a label that is too long",
            superbox(b"test", &"a".repeat(2_000_000), b""),
            LIMIT,
        ),
        (
            "a digest of a file with too many ranges",
            store(
                &named(digest),
                &list(b"cbor", &|_| digest.into(), &ranges, 1),
            ),
            LIMIT,
        ),
        (
            "an assertion with too many values in the output",
            store(
                &named("0"),
                &list(b"cbor", &number, &zeros(50_000).to_bytes(), 1),
            ),
            LIMIT,
        ),
    ]
}

fn credential_cases() -> Vec<Case> {
    let store = sidecar();
    let mut long = store.clone();
    long[3] ^= 0x40;
    let nested = (0..20).fold(Vec::new(), |content, _| superbox(b"test", "a", &content));
    let (mut image, range) = jpeg(&store, 400);
    // The packet number of the second segment.
    let second = range.start as usize + 2 + 18 + 400 + 8;
    image[second + 3] = 9;
    let mut covering = store.clone();
    let len = (store.len() + image_data().len()) as u32;
    covering[..4].copy_from_slice(&len.to_be_bytes());
    let video = |boxes: &[u8]| [file_type(), boxes.to_vec()].concat();
    let again = tiff_directories(b"MM", &[[273, 4, 1, 8, 8]]);
    let tag = &again[10..22];
    let many_tags = [&again[..8], &[0xFF; 2], &tag.repeat(0xFFFF), &again[22..]].concat();
    let (two_tags, _) = tiff(&store);
    let tag = &two_tags[28..40];
    let two_tags = [&two_tags[..26], &[2, 0], tag, tag, &two_tags[40..]].concat();
    let store_start = &superbox(b"c2pa", "", b"")[12..32];
    let zeros = |len| superbox(b"c2pa", "c2pa", &vec![0; len]);
    let segment = [0xFF, 0xE1, 0, 2];
    let chunk = b"\0\0\0\0teXt\0\0\0\0";
    let assertions = superbox(b"c2as", "c2pa.assertions", b"").repeat(2);
    let unsorted_keys: Vec<u8> = (0..0x7FFF_u16)
        .flat_map(|key| [&[0x19][..], &key.wrapping_mul(0x5A5D).to_be_bytes(), &[0]].concat())
        .collect();
    let pad = |bytes: &[u8]| ("pad".into(), Value::Bytes(bytes.to_vec()));
    let pads = Value::Map(vec![pad(b"\0\0"), pad(b"c2pa.forgery")]);
    let two_pads = change_box(&store, "c2pa.signature", &|content| {
        let (description, data) = content.split_at(content[3].into());
        let Ok(Value::Tag(tag, message)) = cbor::parse(&data[8..]) else {
            return Vec::new();
        };
        let mut parts = message.items().to_vec();
        parts[1] = pads.clone();
        let message = Value::Tag(tag, Box::new(Value::Array(parts)));
        [description, &sized(b"cbor", &message.to_bytes())].concat()
    });
    let two_lists = superbox(b"c2pa", "c2pa", &superbox(b"c2ma", "urn:x", &assertions));
    let messages = wrong_messages().into_iter();
    let messages = messages.map(|(name, file)| (name, file, MALFORMED));
    let mut cases = vec![
        (
            "half of a store",
            store[..store.len() / 2].to_vec(),
            MALFORMED,
        ),
        ("a store with a wrong length", long, MALFORMED),
        (
            "a box with no description",
            b"\0\0\0\x08jumb".to_vec(),
            MALFORMED,
        ),
        ("boxes in too many boxes", nested, LIMIT),
        (
            "a store with no manifest",
            superbox(b"c2pa", "c2pa", b""),
            SUCCESS,
        ),
        ("a claim with no content", claim(b""), MALFORMED),
        ("a claim that is a number", claim(&[1]), SUCCESS),
        (
            "a claim with lists in too many lists",
            claim(&[0x81; 40]),
            LIMIT,
        ),
        (
            "a claim with too many values",
            claim(&[&[0x9A, 0, 2, 0, 0][..], &[1; 1 << 17]].concat()),
            LIMIT,
        ),
        (
            "a claim with too many keys",
            claim(&[&[0xB9, 0x7F, 0xFF][..], &unsorted_keys].concat()),
            LIMIT,
        ),
        (
            "a claim with two equal keys",
            claim(b"\xA2\x61a\x01\x61a\x02"),
            MALFORMED,
        ),
        (
            "a claim with two equal keys that have different lengths",
            claim(b"\xA3\x61a\x01\x61b\x01\x78\x01a\x02"),
            MALFORMED,
        ),
        (
            "a signature with two equal keys in its header",
            two_pads,
            MALFORMED,
        ),
        (
            "a claim with a wrong length",
            claim(&[0x9B, 255, 255, 255, 255, 255, 255, 255, 255]),
            MALFORMED,
        ),
        (
            "an image with its segments in a wrong order",
            image,
            MALFORMED,
        ),
        (
            "an image that ends after its start",
            vec![0xFF, 0xD8, 0xFF],
            SUCCESS,
        ),
        (
            "an image with a store near the cap",
            jpeg(&zeros((4 << 20) - 100), 65_000).0,
            SUCCESS,
        ),
        (
            "an image with a store above the cap",
            jpeg(&zeros(4 << 20), 65_000).0,
            LIMIT,
        ),
        (
            "an image with too many segments of a store",
            jpeg(&zeros(5_000), 1).0,
            LIMIT,
        ),
        (
            "an image with too many segments",
            [&JPEG[..2], &segment.repeat(1 << 14), &JPEG[2..]].concat(),
            LIMIT,
        ),
        (
            "an image with too many chunks",
            [&PNG[..33], &chunk.repeat(1 << 16), &PNG[33..]].concat(),
            LIMIT,
        ),
        (
            "a manifest with two lists of assertions",
            two_lists,
            MALFORMED,
        ),
        ("a claim with two values", claim(&[1, 1]), MALFORMED),
        (
            "a video with a store longer than its box",
            media(&covering).0,
            MALFORMED,
        ),
        (
            "a TIFF image with a store longer than its tag",
            tiff(&covering).0,
            MALFORMED,
        ),
        (
            "a video with a box shorter than its header",
            video(b"\0\0\0\x04mdat"),
            MALFORMED,
        ),
        (
            "a video with a box longer than 64 bits",
            video(&[b"\0\0\0\x01mdat", &[0xFF; 8][..]].concat()),
            MALFORMED,
        ),
        (
            "a video with too many boxes",
            video(&sized(b"free", b"").repeat(1 << 16)),
            LIMIT,
        ),
        (
            "a TIFF image that ends in its directory",
            again[..17].to_vec(),
            MALFORMED,
        ),
        (
            "a TIFF image with a directory that is its own next directory",
            again,
            LIMIT,
        ),
        ("a TIFF image with too many tags", many_tags, LIMIT),
        (
            "a TIFF image with two tags of a store in one directory",
            two_tags,
            MALFORMED,
        ),
        (
            "a video with only the box of its update manifests",
            video(&provenance_box("update", &store)),
            MALFORMED,
        ),
        (
            "a PDF file with the start of a store in too many places",
            [PDF, &store_start.repeat(100_000)].concat(),
            LIMIT,
        ),
        (
            "a PDF file with one byte of the start of a store in too many places",
            [PDF, &store_start[18..19].repeat(1_200_000)].concat(),
            LIMIT,
        ),
        (
            "a PDF file that is too long",
            [PDF, &vec![0; 20 << 20]].concat(),
            LIMIT,
        ),
    ];
    cases.extend(messages);
    cases
}

pub(crate) struct Numbers(u64);

impl Numbers {
    pub(crate) fn new(seed: u64) -> Self {
        Numbers(seed | 1)
    }

    pub(crate) fn below(&mut self, end: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % end as u64) as usize
    }
}

fn change(bytes: &mut Vec<u8>, numbers: &mut Numbers) {
    for _ in 0..=numbers.below(4) {
        if bytes.is_empty() {
            return;
        }
        let at = numbers.below(bytes.len());
        match numbers.below(7) {
            0 => bytes[at] = 0,
            1 => bytes[at] = 0xFF,
            2 => bytes[at] ^= 1 << numbers.below(8),
            3 => bytes[at] = numbers.below(256) as u8,
            4 => bytes.truncate(at),
            5 => {
                let end = (at + 1 + numbers.below(24)).min(bytes.len());
                bytes.drain(at..end);
            }
            _ => {
                let end = (at + 1 + numbers.below(24)).min(bytes.len());
                let part = bytes[at..end].to_vec();
                bytes.splice(at..at, part);
            }
        }
    }
}

/// The parts of an archive that a change of the archive itself does not
/// reach, because the checksum of the entry finds the change first.
pub(crate) fn bag_texts() -> Vec<(&'static str, Vec<u8>)> {
    let digest = Algorithm::Sha256.digest(b"note");
    vec![
        (
            "bagit.txt",
            b"BagIt-Version: 0.97\nTag-File-Character-Encoding: UTF-8\n".to_vec(),
        ),
        ("bag-info.txt", b"Payload-Oxum: 4.1\nNote: a\n b\n".to_vec()),
        (
            "fetch.txt",
            b"http://a 4 data/b\nhttp://a - data/c\n".to_vec(),
        ),
        (
            "manifest-sha256.txt",
            format!("{digest}  data/a%25\n{digest} data/b\n").into_bytes(),
        ),
    ]
}

pub(crate) fn bag_with(name: &str, bytes: &[u8]) -> Vec<u8> {
    let mut texts = bag_texts();
    for (known, text) in &mut texts {
        if *known == name {
            *text = bytes.to_vec();
        }
    }
    let mut entries: Vec<(&str, &[u8])> = texts.iter().map(|(n, t)| (*n, t.as_slice())).collect();
    entries.push(("data/a%", b"note"));
    zip(&entries)
}

/// `count` changes of each complete file and of each text file of a bag.
pub(crate) fn changed_files(count: usize) -> impl Iterator<Item = (String, Vec<u8>)> {
    let files = complete_files()
        .into_iter()
        .map(|(name, file)| (name, file, false));
    let texts = bag_texts()
        .into_iter()
        .map(|(name, text)| (name, text, true));
    files.chain(texts).flat_map(move |(name, part, is_in_bag)| {
        let mut numbers = Numbers::new(0x9E37_79B9_7F4A_7C15);
        (0..count).map(move |number| {
            let mut part = part.clone();
            change(&mut part, &mut numbers);
            let file = if is_in_bag {
                bag_with(name, &part)
            } else {
                part
            };
            (format!("{name} {number}"), file)
        })
    })
}
