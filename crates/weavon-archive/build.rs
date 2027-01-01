//! Compresses the cold lookup tables and the MIME table of `weavon-archive` into
//! one LZMA stream.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::{env, fs, io};

use weavon_buildutil::messages;

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=data/mime.tsv");
    println!("cargo:rerun-if-changed=cold_tables");

    let manifest = PathBuf::from(
        env::var_os("CARGO_MANIFEST_DIR")
            .ok_or_else(|| io::Error::other("CARGO_MANIFEST_DIR is missing"))?,
    );
    let out = PathBuf::from(
        env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("OUT_DIR is missing"))?,
    );
    let dir = manifest.join("cold_tables");
    let mut names: Vec<String> = Vec::new();
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| io::Error::other("non-UTF-8 cold_tables file name"))?;
        if !name.starts_with('.') && name.ends_with(".txt") {
            println!("cargo:rerun-if-changed=cold_tables/{name}");
            names.push(name);
        }
    }
    names.sort();

    let mut raw = Vec::new();
    let mut index = String::new();
    let mut slots = String::new();
    let mut next_id = 0usize;
    let omml_tex = read_text(&dir.join("omml_tex.txt"))?;

    for name in &names {
        let stem = name.strip_suffix(".txt").unwrap_or(name);
        let const_name = stem.to_ascii_uppercase();
        let text = read_text(&dir.join(name))?;
        let text = match stem {
            "omml_tex" => omit_next_keys(&text),
            "mathml_mo" => omit_omml_tex(&text, 1, &omml_tex)?,
            "mathml_tex" => omit_omml_tex(&text, 0, &omml_tex)?,
            _ => text,
        };
        let start = raw.len();
        raw.extend_from_slice(text.as_bytes());
        let end = raw.len();
        let _ = writeln!(index, "pub(crate) const {const_name}: usize = {next_id};");
        let _ = writeln!(slots, "    ({start}, {end}),");
        next_id += 1;
    }

    let table = fs::read_to_string(manifest.join("data/mime.tsv"))?;
    let mut previous = "";
    let mut kinds: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for line in table.lines().filter(|line| !line.starts_with('#')) {
        let (ext, mime) = line
            .split_once('\t')
            .filter(|(ext, mime)| !mime.contains('\t') && ext > &previous)
            .ok_or_else(|| {
                io::Error::other(format!("data/mime.tsv: bad or unsorted row {line:?}"))
            })?;
        previous = ext;
        // An empty extension is the last part of the type.
        let own = mime.rsplit(['/', '.', '-']).next() == Some(ext);
        let extensions = kinds.entry(mime).or_default();
        extensions.push(if own { "" } else { ext });
    }
    let mut mime_out = String::new();
    for (mime, extensions) in kinds {
        let _ = writeln!(mime_out, "{mime}\t{}", extensions.join("\t"));
    }
    let start = raw.len();
    raw.extend_from_slice(mime_out.as_bytes());
    let end = raw.len();
    let _ = writeln!(index, "pub(crate) const MIME_TYPES: usize = {next_id};");
    let _ = writeln!(slots, "    ({start}, {end}),");

    let _ = writeln!(index, "const UNCOMPRESSED_LEN: usize = {};", raw.len());
    let _ = writeln!(index, "static SLOTS: &[(u32, u32)] = &[\n{slots}];");

    let compressed = weavon_buildutil::lzma_compress(&raw)?;
    fs::write(out.join("cold-tables.lzma"), &compressed)?;
    fs::write(out.join("cold-tables.rs"), &index)?;
    messages::pack(&["cold!(", "say!("])
}

fn read_text(path: &Path) -> io::Result<String> {
    Ok(fs::read_to_string(path)?.replace("\r\n", "\n"))
}

/// Sorts the pairs of a key and a value, and empties the TeX of each value that
/// is the TeX of the key in a run of `omml`. The TeX starts after `prefix` bytes.
fn omit_omml_tex(text: &str, prefix: usize, omml: &str) -> io::Result<String> {
    let fields: Vec<&str> = omml.split('\0').collect();
    let runs: BTreeMap<&str, &str> = fields
        .as_chunks::<4>()
        .0
        .iter()
        .map(|r| (r[0], r[1]))
        .collect();
    let fields: Vec<&str> = text.split('\0').collect();
    let mut rows = Vec::new();
    for &[key, value] in fields.as_chunks::<2>().0 {
        let (class, tex) = value
            .split_at_checked(prefix)
            .filter(|(_, tex)| !tex.is_empty())
            .ok_or_else(|| io::Error::other(format!("no TeX for {key:?}")))?;
        let own = runs.get(key) == Some(&tex);
        rows.push([key, class, if own { "" } else { tex }]);
    }
    rows.sort_unstable();
    let rows = rows
        .iter()
        .map(|[key, class, tex]| format!("{key}\0{class}{tex}"));
    Ok(rows.collect::<Vec<_>>().join("\0"))
}

/// Empties each key that is the character after the key of the row before. The
/// reader can derive such a key, and a series of different characters compresses badly.
fn omit_next_keys(text: &str) -> String {
    let mut next = None;
    let mut fields: Vec<&str> = text.split('\0').collect();
    for key in fields.iter_mut().step_by(4) {
        let code = key.chars().next().map(u32::from);
        if code.is_some() && code == next {
            *key = "";
        }
        next = code.map(|code| code + 1);
    }
    fields.join("\0")
}
