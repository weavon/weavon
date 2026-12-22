#![allow(dead_code, reason = "each test crate uses a part of the builders")]
#![allow(clippy::expect_used, reason = "a failed step stops the test")]
#![allow(
    clippy::cast_possible_truncation,
    reason = "a fixture is smaller than each field of its format"
)]

pub(crate) mod archive;
pub(crate) mod credential;
pub(crate) mod damage;
pub(crate) mod tampered;

use provenance::audit::{Entry, Event, to_ndjson};
use provenance::c2pa::{Action, DataHash, Exclusion, ManifestBuilder, Signer, SigningAlgorithm};
use provenance::digest::Algorithm;

use credential::sized;

pub(crate) const DAT: &[u8] = include_bytes!("production.dat");
pub(crate) const DAT_1252: &[u8] = include_bytes!("windows-1252.dat");
pub(crate) const OPT: &[u8] = include_bytes!("production.opt");
pub(crate) const EDRM: &[u8] = include_bytes!("production.xml");
pub(crate) const BAG: &[u8] = include_bytes!("bag.zip");
pub(crate) const BAG_TAR: &[u8] = include_bytes!("bag.tar.gz");
pub(crate) const PREMIS: &[u8] = include_bytes!("premis.xml");
pub(crate) const METS: &[u8] = include_bytes!("mets.xml");
pub(crate) const TRAIL: &[u8] = include_bytes!("trail.json");
pub(crate) const JPEG: &[u8] = include_bytes!("photo.jpg");
pub(crate) const PNG: &[u8] = include_bytes!("photo.png");
pub(crate) const PDF: &[u8] = b"%PDF-2.0\n%%EOF\n";
/// The certificate of `CN=Test Signer`, with an ECDSA key on the curve P-256.
pub(crate) const CERTIFICATE: &[u8] = include_bytes!("signer.der");

pub(crate) const LABEL: &str = "urn:c2pa:8a1f4a3c-6d0e-4b57-9a55-0c5a3f5f1d20";
pub(crate) const LATER_LABEL: &str = "urn:c2pa:5d1f7f0a-8b0c-4c7c-9a52-6a6f5b1f0e77";

pub(crate) fn covered(asset: &[u8], exclusions: &[Exclusion]) -> Vec<u8> {
    let mut covered = Vec::new();
    let mut at = 0;
    for range in exclusions {
        covered.extend(&asset[at..range.start as usize]);
        at = (range.start + range.len) as usize;
    }
    covered.extend(&asset[at..]);
    covered
}

pub(crate) fn builder(asset: &[u8], exclusions: Vec<Exclusion>) -> ManifestBuilder<'static> {
    let digest = Algorithm::Sha256.digest(&covered(asset, &exclusions));
    ManifestBuilder {
        label: LABEL,
        title: "Harbour photo",
        instance: "xmp:iid:27b1c7a0-3a0e-4c8b-8a0a-6f7f6c2f9d11",
        generator: ("Weavon", "1.0"),
        actions: vec![
            Action {
                name: "c2pa.created",
                time: "2026-12-22T08:30:00Z",
                source_type: "http://cv.iptc.org/newscodes/digitalsourcetype/digitalCreation",
            },
            Action {
                name: "c2pa.converted",
                ..Action::default()
            },
        ],
        data_hash: DataHash {
            exclusions,
            algorithm: Algorithm::Sha256,
            digest,
        },
    }
}

/// A signer with a constant value. The plugin does not verify the value.
pub(crate) fn signer() -> Signer<'static> {
    Signer {
        algorithm: SigningAlgorithm::Es256,
        certificates: vec![CERTIFICATE.to_vec()],
        sign: &|_| Ok(vec![0x5A; 64]),
    }
}

pub(crate) fn sidecar() -> Vec<u8> {
    let builder = builder(JPEG, Vec::new());
    builder.build(&signer()).expect("the store builds")
}

pub(crate) fn with_store(
    signer: &Signer<'_>,
    embed: impl Fn(&[u8]) -> (Vec<u8>, Exclusion),
) -> Vec<u8> {
    credential::embedded(embed, |file, range| {
        let builder = builder(file, vec![range]);
        builder.build(signer).expect("the store builds")
    })
}

/// Gives the first superbox in `file` the length zero, so the box continues
/// to the end of the data around it.
pub(crate) fn open_ended(mut file: Vec<u8>) -> Vec<u8> {
    let at = file.windows(4).position(|name| name == b"jumb");
    let at = at.expect("the file has a superbox");
    file[at - 4..at].fill(0);
    file
}

pub(crate) fn insert(asset: &[u8], at: usize, bytes: &[u8]) -> (Vec<u8>, Exclusion) {
    let range = Exclusion {
        start: at as u64,
        len: bytes.len() as u64,
    };
    ([&asset[..at], bytes, &asset[at..]].concat(), range)
}

pub(crate) fn jpeg_segments(store: &[u8], part: usize) -> Vec<u8> {
    let (header, content) = store.split_at(8);
    let mut segments = Vec::new();
    for (packet, part) in (1u32..).zip(content.chunks(part)) {
        let len = 2 + 2 + 2 + 4 + header.len() + part.len();
        segments.extend([0xFF, 0xEB]);
        segments.extend((len as u16).to_be_bytes());
        segments.extend(b"JP\0\x01");
        segments.extend(packet.to_be_bytes());
        segments.extend(header);
        segments.extend(part);
    }
    segments
}

pub(crate) fn jpeg(store: &[u8], part: usize) -> (Vec<u8>, Exclusion) {
    insert(JPEG, 2, &jpeg_segments(store, part))
}

fn png_chunk(store: &[u8]) -> Vec<u8> {
    let mut chunk = (store.len() as u32).to_be_bytes().to_vec();
    chunk.extend(b"caBX");
    chunk.extend(store);
    let mut crc = flate2::Crc::new();
    crc.update(&chunk[4..]);
    chunk.extend(crc.sum().to_be_bytes());
    chunk
}

pub(crate) fn png(store: &[u8]) -> (Vec<u8>, Exclusion) {
    insert(PNG, 33, &png_chunk(store))
}

fn riff_chunk(store: &[u8]) -> Vec<u8> {
    let mut chunk = [b"C2PA", &(store.len() as u32).to_le_bytes()[..], store].concat();
    chunk.resize(chunk.len().next_multiple_of(2), 0);
    chunk
}

pub(crate) fn riff(store: &[u8]) -> (Vec<u8>, Exclusion) {
    let chunk = riff_chunk(store);
    let len = (4 + chunk.len() + 12) as u32;
    let file = [b"RIFF", &len.to_le_bytes()[..], b"WEBPVP8 \x04\0\0\0data"].concat();
    insert(&file, 12, &chunk)
}

pub(crate) fn provenance_box(purpose: &str, store: &[u8]) -> Vec<u8> {
    const TYPE: [u8; 16] = [
        0xD8, 0xFE, 0xC3, 0xD6, 0x1B, 0x0E, 0x48, 0x3C, 0x92, 0x97, 0x58, 0x28, 0x87, 0x7E, 0xC4,
        0x81,
    ];
    let content = [&TYPE[..], &[0; 4], purpose.as_bytes(), &[0; 9], store];
    sized(b"uuid", &content.concat())
}

pub(crate) fn file_type() -> Vec<u8> {
    sized(b"ftyp", b"isom\0\0\0\0isom")
}

pub(crate) fn image_data() -> Vec<u8> {
    sized(b"mdat", b"image")
}

pub(crate) fn media(store: &[u8]) -> (Vec<u8>, Exclusion) {
    let place = provenance_box("manifest", store);
    let head = place.len() - store.len();
    let start = [&file_type(), &place[..head]].concat();
    let file = [start.as_slice(), &image_data()].concat();
    insert(&file, start.len(), store)
}

/// A TIFF file with the byte order `order`. Each directory has one tag, which
/// is a list of its identifier, type, length, and value, and the offset of the
/// next directory.
pub(crate) fn tiff_directories(order: &[u8; 2], directories: &[[usize; 5]]) -> Vec<u8> {
    let short = |number: usize| match order {
        b"II" => (number as u16).to_le_bytes(),
        _ => (number as u16).to_be_bytes(),
    };
    let long = |number: usize| match order {
        b"II" => (number as u32).to_le_bytes(),
        _ => (number as u32).to_be_bytes(),
    };
    let mut file = [&order[..], &short(42), &long(8)].concat();
    for [tag, kind, len, value, next] in directories {
        for number in [1, *tag, *kind] {
            file.extend(short(number));
        }
        for number in [*len, *value, *next] {
            file.extend(long(number));
        }
    }
    file
}

/// A TIFF file with its image in the first directory and its store in the last
/// one.
pub(crate) fn tiff_in(order: &[u8; 2], store: &[u8]) -> (Vec<u8>, Exclusion) {
    let start = 44;
    let image = [273, 4, 1, start + store.len(), 26];
    let last = [0xCD41, 7, store.len(), start, 0];
    let file = [tiff_directories(order, &[image, last]), image_data()].concat();
    insert(&file, start, store)
}

pub(crate) fn tiff(store: &[u8]) -> (Vec<u8>, Exclusion) {
    tiff_in(b"II", store)
}

pub(crate) fn revised_files() -> Vec<(&'static str, Vec<u8>)> {
    let last_chunk = PNG.len() - 12;
    let image = JPEG.len() - 2;
    vec![
        (
            "revised.pdf",
            revised(with_store(&signer(), pdf), 0, pdf_object),
        ),
        (
            "revised.png",
            revised(
                with_store(&signer(), png),
                PNG.len() - last_chunk,
                png_chunk,
            ),
        ),
        (
            "revised.jpg",
            revised(signed_jpeg(), image, |store| jpeg_segments(store, 400)),
        ),
    ]
}

pub(crate) fn images_with_more_data() -> [Vec<u8>; 2] {
    [
        revised(with_store(&signer(), png), 0, png_chunk),
        revised(with_store(&signer(), riff), 0, riff_chunk),
    ]
}

fn revised(first: Vec<u8>, rest: usize, wrap: fn(&[u8]) -> Vec<u8>) -> Vec<u8> {
    let at = first.len() - rest;
    credential::embedded(
        |store| insert(&first, at, &wrap(store)),
        |file, place| {
            let mut builder = builder(file, vec![place]);
            builder.label = LATER_LABEL;
            builder.build(&signer()).expect("the store builds")
        },
    )
}

pub(crate) fn pdf_with_photo() -> Vec<u8> {
    let photo = signed_jpeg();
    let head = format!("2 0 obj\n<</Length {}>>\nstream\n", photo.len());
    let photo = [head.as_bytes(), &photo, b"\nendstream\nendobj\n"].concat();
    let file = [PDF, &photo].concat();
    with_store(&signer(), |store| insert(&file, 9, &pdf_object(store)))
}

pub(crate) fn pdf_object(store: &[u8]) -> Vec<u8> {
    let head = format!(
        "1 0 obj\n<</Type/EmbeddedFile/Length {}>>\nstream\n",
        store.len()
    );
    [head.as_bytes(), store, b"\nendstream\nendobj\n"].concat()
}

pub(crate) fn pdf(store: &[u8]) -> (Vec<u8>, Exclusion) {
    insert(PDF, 9, &pdf_object(store))
}

pub(crate) fn signed_jpeg() -> Vec<u8> {
    with_store(&signer(), |store| jpeg(store, 60_000))
}

pub(crate) fn trail(events: usize) -> String {
    let event = |number: usize| Event {
        time: format!("2026-12-22T{:02}:{:02}:00Z", number / 60, number % 60),
        actor: "weavon".into(),
        action: "convert".into(),
        object: format!("file-{number}.docx"),
        after: format!("sha256:{number:064}"),
        ..Event::default()
    };
    let events: Vec<Event> = (0..events).map(event).collect();
    let entry = Entry {
        control_number: "WVN0000004".into(),
        date: "2026-03-02".into(),
        author: "Ada Byron".into(),
        basis: "Attorney-client".into(),
        description: "Email that asks for legal advice".into(),
        ..Entry::default()
    };
    to_ndjson(&events, &[entry])
}

pub(crate) fn complete_files() -> Vec<(&'static str, Vec<u8>)> {
    let mut files = vec![
        ("production.dat", DAT.to_vec()),
        ("windows-1252.dat", DAT_1252.to_vec()),
        ("production.opt", OPT.to_vec()),
        ("production.xml", EDRM.to_vec()),
        ("bag.zip", BAG.to_vec()),
        ("bag.tar.gz", BAG_TAR.to_vec()),
        ("bag-zip64.zip", archive::zip64(BAG)),
        ("premis.xml", PREMIS.to_vec()),
        ("mets.xml", METS.to_vec()),
        ("trail.json", TRAIL.to_vec()),
        ("trail.ndjson", trail(3).into_bytes()),
        ("photo.c2pa", sidecar()),
        ("signed.jpg", signed_jpeg()),
        ("signed.png", with_store(&signer(), png)),
        ("signed.pdf", with_store(&signer(), pdf)),
        ("signed.webp", with_store(&signer(), riff)),
        ("signed.mp4", with_store(&signer(), media)),
        ("signed.tif", with_store(&signer(), tiff)),
        ("open-ended.png", open_ended(with_store(&signer(), png))),
        ("open-ended.pdf", open_ended(with_store(&signer(), pdf))),
        ("open-ended.webp", open_ended(with_store(&signer(), riff))),
        ("open-ended.mp4", open_ended(with_store(&signer(), media))),
        ("open-ended.tif", open_ended(with_store(&signer(), tiff))),
        ("photo.pdf", pdf_with_photo()),
    ];
    files.extend(revised_files());
    files
}
