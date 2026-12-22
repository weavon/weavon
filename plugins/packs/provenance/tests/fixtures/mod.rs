#![allow(dead_code, reason = "each test crate uses a part of the builders")]
#![allow(clippy::expect_used, reason = "a failed step stops the test")]

pub(crate) mod damage;

use provenance::audit::{Entry, Event, to_ndjson};
use provenance::c2pa::{Action, DataHash, Exclusion, ManifestBuilder, Signer, SigningAlgorithm};
use provenance::digest::Algorithm;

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

pub(crate) fn builder(asset: &[u8], exclusions: Vec<Exclusion>) -> ManifestBuilder<'static> {
    let mut covered = Vec::new();
    let mut at = 0;
    for range in &exclusions {
        covered.extend(&asset[at..range.start as usize]);
        at = (range.start + range.len) as usize;
    }
    covered.extend(&asset[at..]);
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
            digest: Algorithm::Sha256.digest(&covered),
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

/// Puts the manifest store in `asset` with `embed`, which gives the file and
/// the range of the store. The length of the store must be known before its
/// digest, so the function builds the store until the length stays the same.
pub(crate) fn with_store(
    signer: &Signer<'_>,
    embed: impl Fn(&[u8]) -> (Vec<u8>, Exclusion),
) -> Vec<u8> {
    let mut store = vec![0; 1_000];
    loop {
        let (file, range) = embed(&store);
        let next = builder(&file, vec![range])
            .build(signer)
            .expect("the store builds");
        if next.len() == store.len() {
            return embed(&next).0;
        }
        store = next;
    }
}

fn insert(asset: &[u8], at: usize, bytes: &[u8]) -> (Vec<u8>, Exclusion) {
    let range = Exclusion {
        start: at as u64,
        len: bytes.len() as u64,
    };
    ([&asset[..at], bytes, &asset[at..]].concat(), range)
}

/// Puts `store` after the start of the image, with `part` bytes of the store
/// in each segment.
pub(crate) fn jpeg(store: &[u8], part: usize) -> (Vec<u8>, Exclusion) {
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
    insert(JPEG, 2, &segments)
}

/// Puts `store` in a chunk `caBX` after the header chunk.
pub(crate) fn png(store: &[u8]) -> (Vec<u8>, Exclusion) {
    let mut chunk = (store.len() as u32).to_be_bytes().to_vec();
    chunk.extend(b"caBX");
    chunk.extend(store);
    let mut crc = flate2::Crc::new();
    crc.update(&chunk[4..]);
    chunk.extend(crc.sum().to_be_bytes());
    insert(PNG, 33, &chunk)
}

pub(crate) fn pdf(store: &[u8]) -> (Vec<u8>, Exclusion) {
    let head = format!(
        "1 0 obj\n<</Type/EmbeddedFile/Length {}>>\nstream\n",
        store.len()
    );
    insert(
        PDF,
        9,
        &[head.as_bytes(), store, b"\nendstream\nendobj\n"].concat(),
    )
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
    vec![
        ("production.dat", DAT.to_vec()),
        ("windows-1252.dat", DAT_1252.to_vec()),
        ("production.opt", OPT.to_vec()),
        ("production.xml", EDRM.to_vec()),
        ("bag.zip", BAG.to_vec()),
        ("bag.tar.gz", BAG_TAR.to_vec()),
        ("premis.xml", PREMIS.to_vec()),
        ("mets.xml", METS.to_vec()),
        ("trail.json", TRAIL.to_vec()),
        ("trail.ndjson", trail(3).into_bytes()),
        ("photo.c2pa", sidecar()),
        ("signed.jpg", signed_jpeg()),
        ("signed.png", with_store(&signer(), png)),
        ("signed.pdf", with_store(&signer(), pdf)),
    ]
}
