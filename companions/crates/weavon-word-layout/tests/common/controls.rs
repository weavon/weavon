use std::{env, fs, path::Path};
use weavon_base::{
    Fuel,
    hash::Sha256,
    json::{JsonKind, JsonRef, JsonValue},
};
/// The variable that holds the path of the control manifest.
const MANIFEST: &str = "WEAVON_TIKA_MANIFEST";
const PIN: &str = "aa870aa38fd1dbd9540c994178cf4379fb720b5d6e403c9889720344eed494a2";
const NAMES: [&str; 11] = [
    "footnotes",
    "testcomment",
    "testword-boldhyperlink",
    "testword-charts",
    "testword",
    "testword-endnote-table",
    "testword-features",
    "testword-multi-authors",
    "testword-numbered-list",
    "testword-text-box",
    "testword-various",
];
fn string<'a>(obj: JsonRef<'a>, key: &str) -> &'a str {
    match obj.get(key).unwrap().kind() {
        JsonKind::String(s) => s,
        _ => panic!("missing {key}"),
    }
}
pub fn load() -> Vec<(String, Vec<u8>)> {
    let Some(path) = env::var_os(MANIFEST) else {
        eprintln!("SKIP unscored Tika controls. {MANIFEST} does not name the manifest.");
        return Vec::new();
    };
    let manifest = fs::read(path).unwrap();
    assert_eq!(format!("{:x}", Sha256::digest(&manifest)), PIN);
    let json =
        JsonValue::parse_bytes(&manifest, &mut Fuel::new(256 << 20, 500_000_000, 96)).unwrap();
    let root = json.root();
    let files = root.get("files").unwrap();
    let roots = root.get("roots").unwrap();
    let folder = Path::new(string(roots, "env")).canonicalize().unwrap();
    let mut out = Vec::new();
    for id in NAMES {
        let filename = format!("tika-{id}-docx.docx");
        let key = format!("env/{filename}");
        let item = files.get(&key).unwrap();
        for (k, v) in [
            ("scope", "fixture only"),
            ("format", ".docx"),
            ("attribution", "apache/tika@a40d54f6a6d9"),
            ("licence", "Apache-2.0"),
            ("status", "VERIFIED"),
            ("use", "control or derivative only"),
        ] {
            assert_eq!(string(item, k), v);
        }
        let path = folder.join(filename).canonicalize().unwrap();
        assert!(path.starts_with(&folder));
        let bytes = fs::read(path).unwrap();
        assert_eq!(
            format!("{:x}", Sha256::digest(&bytes)),
            string(item, "sha256")
        );
        out.push((format!("tika-{id}"), bytes));
    }
    out
}
