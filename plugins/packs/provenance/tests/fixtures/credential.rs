use provenance::c2pa::cbor::Value;
use provenance::c2pa::{Exclusion, jumbf};
use provenance::digest::Algorithm;

use super::sidecar;

pub(crate) fn superbox(kind: &[u8; 4], label: &str, content: &[u8]) -> Vec<u8> {
    let suffix = [
        0x00, 0x11, 0x00, 0x10, 0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71,
    ];
    let description = [&kind[..], &suffix, &[3], label.as_bytes(), &[0]].concat();
    sized(
        b"jumb",
        &[sized(b"jumd", &description), content.to_vec()].concat(),
    )
}

pub(crate) fn sized(name: &[u8; 4], bytes: &[u8]) -> Vec<u8> {
    let len = bytes.len() as u32 + 8;
    [&len.to_be_bytes()[..], name, bytes].concat()
}

/// Changes the content of the superbox with the label `label`. The content
/// starts with the description of the superbox. The function ends at data that
/// is not a box, because [`embedded`] starts with such data.
pub(crate) fn change_box(
    mut boxes: &[u8],
    label: &str,
    change: &dyn Fn(&[u8]) -> Vec<u8>,
) -> Vec<u8> {
    let mut changed = Vec::new();
    while let Some((len, _)) = boxes.split_first_chunk() {
        if *len == [0; 4] {
            return boxes.to_vec();
        }
        let (first, rest) = boxes.split_at(u32::from_be_bytes(*len) as usize);
        boxes = rest;
        if &first[4..8] != b"jumb" {
            changed.extend(first);
            continue;
        }
        let mut content = change_box(&first[8..], label, change);
        let label_at = 8 + 16 + 1;
        if content[label_at..].starts_with(&[label.as_bytes(), &[0]].concat()) {
            content = change(&content);
        }
        changed.extend(sized(b"jumb", &content));
    }
    changed
}

pub(crate) fn actions(name: &str) -> Value {
    let action = Value::map([("action", name.into())]);
    Value::map([("actions", Value::Array(vec![action]))])
}

pub(crate) fn range(start: u64, len: u64) -> Value {
    Value::map([
        ("start", Value::Int(start.into())),
        ("length", Value::Int(len.into())),
    ])
}

pub(crate) fn data_hash(covered: &[u8], exclusions: Value) -> Value {
    Value::map([
        ("exclusions", exclusions),
        ("alg", "sha256".into()),
        ("hash", Value::Bytes(Algorithm::Sha256.digest(covered).0)),
    ])
}

pub(crate) struct Draft<'b> {
    pub(crate) label: &'b str,
    pub(crate) named: Vec<(&'b str, Value)>,
    pub(crate) other: Vec<(&'b str, Value)>,
    pub(crate) removed: Vec<&'b str>,
    pub(crate) claim: Vec<(&'b str, Value)>,
}

fn data_box(kind: &[u8; 4], label: &str, data: &Value) -> Vec<u8> {
    superbox(kind, label, &sized(b"cbor", &data.to_bytes()))
}

impl Draft<'_> {
    fn manifest(&self) -> Vec<u8> {
        let mut references = Vec::new();
        let mut assertions = Vec::new();
        for (label, data) in &self.named {
            let assertion = data_box(b"cbor", label, data);
            let digest = Algorithm::Sha256.digest(&assertion[8..]);
            let url = format!("self#jumbf=c2pa.assertions/{label}");
            references.push(Value::map([
                ("url", Value::Text(url)),
                ("hash", Value::Bytes(digest.0)),
            ]));
            if !self.removed.contains(label) {
                assertions.extend(assertion);
            }
        }
        for (label, data) in &self.other {
            assertions.extend(data_box(b"cbor", label, data));
        }
        let mut claim = vec![("created_assertions", Value::Array(references))];
        claim.extend(self.claim.iter().cloned());
        let sidecar = sidecar();
        let boxes = jumbf::parse(&sidecar).expect("the boxes read");
        let signature = boxes[0].children[0].child("c2pa.signature");
        let signature = signature.expect("the manifest has a signature").bytes;
        let content = [
            superbox(b"c2as", "c2pa.assertions", &assertions),
            data_box(b"c2cl", "c2pa.claim.v2", &Value::map(claim)),
            sized(b"jumb", signature),
        ];
        superbox(b"c2ma", self.label, &content.concat())
    }
}

pub(crate) fn store(drafts: &[Draft<'_>]) -> Vec<u8> {
    let manifests = drafts.iter().flat_map(Draft::manifest).collect::<Vec<u8>>();
    superbox(b"c2pa", "c2pa", &manifests)
}

/// Puts the store that `make` gives in a file with `embed`. The digest of the
/// file depends on the length of the store, and the store has the digest. So the
/// function makes the store again until its length stays the same.
pub(crate) fn embedded(
    embed: impl Fn(&[u8]) -> (Vec<u8>, Exclusion),
    make: impl Fn(&[u8], Exclusion) -> Vec<u8>,
) -> Vec<u8> {
    let mut store = vec![0; 1_000];
    loop {
        let (file, range) = embed(&store);
        let next = make(&file, range);
        if next.len() == store.len() {
            return embed(&next).0;
        }
        store = next;
    }
}
