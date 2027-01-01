//! Packs the message texts and the XML texts into one zlib stream.

use std::io;

use weavon_buildutil::messages;

const TABLES: [(&str, &[&str]); 2] = [
    (
        "messages",
        &["edit_err!(", "chart_err!(", "say!(", "cold!("],
    ),
    ("xml", &["xml!(", "fill!(", "filled!("]),
];

fn encode_entries(texts: &[String], out: &mut String) {
    for text in texts {
        out.push_str(&text.replace("{}", "\u{1}").replace("{0}", "\u{2}"));
        out.push('\0');
    }
}

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    let mut all = String::new();
    for (table, macros) in TABLES {
        encode_entries(&messages::collect(table, macros)?, &mut all);
    }
    std::fs::write(
        messages::folder("OUT_DIR")?.join("texts.zlib"),
        weavon_buildutil::zlib(all.as_bytes())?,
    )
}
