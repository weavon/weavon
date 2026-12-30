use super::support::{document, room};
use std::{fs, path::Path};
use weavon_base::hash::Sha256;
use weavon_norm::{Role, Room};

pub fn sweep(dir: &Path, mut visit: impl FnMut(&Room)) {
    let index = fs::read_to_string(dir.join("index.tsv")).unwrap();
    assert_eq!(
        Sha256::digest(index.as_bytes()).to_string(),
        "db48df16c7c535495dfd4d4f2a9f37b24864e78b341711ac1e747bed0755fd6d"
    );

    for line in index.lines() {
        let (name, meta) = line.split_once('\t').unwrap();
        let (digest, role) = meta.split_once('\t').unwrap();
        let text = fs::read_to_string(dir.join(name)).unwrap();
        assert_eq!(Sha256::digest(text.as_bytes()).to_string(), digest);
        let mut r = room("", &[]);
        r.baseline.text_date = None;
        r.baseline.document = document(name, &text);
        r.role = if role == "agreement" {
            Role::Agreement
        } else {
            Role::Regulation
        };
        visit(&r);
    }
}
