//! Compresses groups of embedded data files.
//! The index gives the compressed range of each group and the range of each
//! text in that group. The label texts store their shared term names separately.

#[path = "build/fonts.rs"]
mod fonts;
#[path = "build/index.rs"]
mod index;

use std::env;
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::PathBuf;

/// The files that only the crate reads, with the name of the constant that
/// holds their slot.
const PRIVATE: &[(&str, &str)] = &[
    ("babel_aliases.tsv", "BABEL_ALIASES"),
    ("csl/locales.tsv", "CSL_LOCALES"),
    ("csl/weavon-author-date.csl", "CSL_STYLE"),
];

/// The label table: a header row, then tag, term and value.
const TERMS: &str = "terms.tsv";

/// The values of each tag of the label table, in the order of the file, and
/// the terms of the first tag.
type Labels = (Vec<(String, String)>, Vec<String>);

/// Splits the label table into the values of each tag. The build stops if
/// a tag does not have the same terms in the same order as the first tag.
fn labels(table: &str) -> io::Result<Labels> {
    let mut tags: Vec<(String, Vec<String>, String)> = Vec::new();
    for row in table.lines().skip(1) {
        let mut cells = row.split('\t');
        let (Some(tag), Some(term), Some(value), None) =
            (cells.next(), cells.next(), cells.next(), cells.next())
        else {
            return Err(io::Error::other(format!("{TERMS}: bad row {row:?}")));
        };
        match tags.last_mut() {
            Some((last, terms, values)) if last == tag => {
                terms.push(term.to_string());
                values.push('\n');
                values.push_str(value);
            }
            _ => tags.push((tag.to_string(), vec![term.to_string()], value.to_string())),
        }
    }
    let first = tags
        .first()
        .map(|(_, terms, _)| terms.clone())
        .unwrap_or_default();
    let mut lower: Vec<String> = Vec::new();
    for (tag, terms, _) in &tags {
        if *terms != first {
            return Err(io::Error::other(format!(
                "{TERMS}: the terms of {tag} differ"
            )));
        }
        lower.push(tag.to_ascii_lowercase());
    }
    lower.sort();
    if lower.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(io::Error::other(format!(
            "{TERMS}: a tag occurs in two places"
        )));
    }
    let values = tags
        .into_iter()
        .map(|(tag, _, values)| (tag, values))
        .collect();
    Ok((values, first))
}

/// Writes the compressed groups and the end offsets of their texts.
fn compress(texts: &[(String, bool)]) -> io::Result<(Vec<u8>, String, String)> {
    const MAX_ITEMS: usize = 512;
    const MAX_BYTES: usize = 256 * 1024;
    let mut texts = texts.iter().peekable();
    let mut blob = Vec::new();
    let mut groups = String::new();
    let mut slots = String::new();
    let mut slot_count = 0usize;
    while let Some((text, standalone)) = texts.next() {
        let start = blob.len();
        let mut raw = text.as_bytes().to_vec();
        let mut end = raw.len();
        writeln!(slots, "    {end},").map_err(io::Error::other)?;
        slot_count += 1;
        for _ in 1..MAX_ITEMS {
            let Some((next, _)) = texts.next_if(|(next, separate)| {
                !standalone && !separate && end + next.len() <= MAX_BYTES
            }) else {
                break;
            };
            end += next.len();
            raw.extend_from_slice(next.as_bytes());
            writeln!(slots, "    {end},").map_err(io::Error::other)?;
            slot_count += 1;
        }
        blob.extend(weavon_buildutil::zlib(&raw)?);
        writeln!(
            groups,
            "    ({start}, {}, {end}, {slot_count}),",
            blob.len()
        )
        .map_err(io::Error::other)?;
    }
    Ok((blob, groups, slots))
}

fn public_templates(data: &std::path::Path) -> io::Result<Vec<String>> {
    let mut public = ["creole.lua", "dzslides/template.html", "init.lua"]
        .map(String::from)
        .to_vec();
    for entry in fs::read_dir(data.join("templates"))? {
        let name = entry?
            .file_name()
            .into_string()
            .map_err(|name| io::Error::other(format!("template name is not UTF-8: {name:?}")))?;
        if !name.starts_with('.') {
            public.push(format!("templates/{name}"));
        }
    }
    public.sort();
    Ok(public)
}

// Keep related templates together so they share dictionary entries.
fn family_key(path: &str) -> (u8, &str) {
    let group = if path.ends_with(".html")
        || path.ends_with(".html4")
        || path.ends_with(".html5")
        || path.ends_with(".epub2")
        || path.ends_with(".epub3")
        || path.ends_with(".chunkedhtml")
        || path.ends_with(".revealjs")
        || path.ends_with(".slidy")
        || path.ends_with(".slideous")
        || path.ends_with(".s5")
        || path.ends_with(".dzslides")
    {
        0
    } else if path.ends_with(".latex") || path.ends_with(".beamer") || path.ends_with(".context") {
        1
    } else if path.ends_with(".jats")
        || path.ends_with(".jats_archiving")
        || path.ends_with(".jats_articleauthoring")
        || path.ends_with(".jats_publishing")
        || path.ends_with(".docbook4")
        || path.ends_with(".docbook5")
        || path.ends_with(".tei")
        || path.ends_with(".opml")
        || path.ends_with(".icml")
        || path.ends_with(".opendocument")
        || path.ends_with(".openxml")
        || path.ends_with(".csl")
    {
        2
    } else if path.ends_with(".tsv") {
        4
    } else {
        3
    };
    (group, path)
}

struct TextSlots {
    public: Vec<(String, usize)>,
    private: Vec<(String, usize)>,
    tags: Vec<(String, usize)>,
    terms: Vec<String>,
}

fn pack_texts(
    data: &std::path::Path,
    public: &[String],
) -> io::Result<(Vec<(String, bool)>, TextSlots)> {
    let mut ordered: Vec<(String, bool)> = public
        .iter()
        .map(|p| (p.clone(), true))
        .chain(PRIVATE.iter().map(|(p, _)| ((*p).to_string(), false)))
        .collect();
    ordered.sort_by(|a, b| family_key(&a.0).cmp(&family_key(&b.0)));

    let mut texts = Vec::new();
    let mut public_slots: Vec<(String, usize)> = Vec::with_capacity(public.len());
    let mut private_slots: Vec<(String, usize)> = Vec::with_capacity(PRIVATE.len());
    for (path, is_public) in &ordered {
        println!("cargo:rerun-if-changed=data/{path}");
        let slot = texts.len();
        if *is_public {
            public_slots.push((path.clone(), slot));
        } else {
            private_slots.push((path.clone(), slot));
        }
        let text = if path == "csl/locales.tsv" {
            csl_table(data, "locales")?
        } else {
            fs::read_to_string(data.join(path))?.replace("\r\n", "\n")
        };
        texts.push((text, false));
    }
    public_slots.sort_by(|a, b| a.0.cmp(&b.0));
    println!("cargo:rerun-if-changed=data/{TERMS}");
    let (values, terms) = labels(&fs::read_to_string(data.join(TERMS))?)?;
    let mut tags = Vec::new();
    for (tag, text) in values {
        tags.push((tag.to_ascii_lowercase(), texts.len()));
        texts.push((text, false));
    }
    tags.sort();
    let text_slots = TextSlots {
        public: public_slots,
        private: private_slots,
        tags,
        terms,
    };
    Ok((texts, text_slots))
}

fn main() -> io::Result<()> {
    let manifest = env::var_os("CARGO_MANIFEST_DIR")
        .ok_or_else(|| io::Error::other("CARGO_MANIFEST_DIR is missing"))?;
    let data = PathBuf::from(manifest).join("data");
    println!("cargo:rerun-if-changed=data");
    let public = public_templates(&data)?;
    let aliases = fs::read_to_string(data.join("babel_aliases.tsv"))?;
    let keys = aliases
        .lines()
        .skip(1)
        .filter_map(|row| row.split_once('\t').map(|(key, _)| key));
    if !keys.is_sorted() {
        return Err(io::Error::other("Babel aliases are out of order"));
    }
    let (texts, text_slots) = pack_texts(&data, &public)?;
    let (blob, groups, slots) = compress(&texts)?;
    let index = index::write_index(texts.len(), &text_slots, &groups, &slots)?;
    let out = PathBuf::from(
        env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("OUT_DIR is missing"))?,
    );
    let font_files: io::Result<Vec<Vec<u8>>> = fonts::FILES
        .iter()
        .map(|path| fs::read(data.join(path)))
        .collect();
    fs::write(out.join("fonts-bundle.lzma"), fonts::pack(&font_files?)?)?;
    pack_cold_tables(&data, &out)?;
    pack_csl_terms(&data, &out)?;
    fs::write(out.join("data.zlib"), &blob)?;
    fs::write(out.join("data-index.rs"), index)
}

/// Reads a CSL table. With the feature `full-csl-locales`, the rows of a tag
/// in the extended table replace the rows of that tag in the base table.
fn csl_table(data: &std::path::Path, name: &str) -> io::Result<String> {
    let read = |file: String| -> io::Result<String> {
        println!("cargo:rerun-if-changed=data/csl/{file}");
        Ok(fs::read_to_string(data.join("csl").join(file))?.replace("\r\n", "\n"))
    };
    let base = read(format!("{name}.tsv"))?;
    if env::var_os("CARGO_FEATURE_FULL_CSL_LOCALES").is_none() {
        return Ok(base);
    }
    let extended = read(format!("{name}-extended.tsv"))?;
    let tag = |row: &str| row.split('\t').next().unwrap_or_default().to_string();
    let replaced: std::collections::BTreeSet<String> = extended.lines().skip(1).map(tag).collect();
    let mut rows: Vec<&str> = base
        .lines()
        .skip(1)
        .filter(|row| !replaced.contains(&tag(row)))
        .chain(extended.lines().skip(1))
        .collect();
    rows.sort_by_key(|row| tag(row));
    let header = base.lines().next().unwrap_or_default();
    Ok(format!("{header}\n{}\n", rows.join("\n")))
}

fn pack_csl_terms(data: &std::path::Path, out: &std::path::Path) -> io::Result<()> {
    use std::collections::BTreeMap;
    let raw = csl_table(data, "terms")?;
    let mut by_tag: BTreeMap<String, Vec<[String; 7]>> = BTreeMap::new();
    let mut name_set = std::collections::BTreeSet::new();
    for line in raw.lines().skip(1) {
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() != 9 {
            return Err(io::Error::other(format!("csl/terms.tsv: bad row {line:?}")));
        }
        if !matches!(cols[8], "linguistic" | "style-manual" | "observed" | "cldr") {
            return Err(io::Error::other(format!(
                "csl/terms.tsv: bad source {}",
                cols[8]
            )));
        }
        name_set.insert(cols[1].to_string());
        by_tag.entry(cols[0].to_string()).or_default().push([
            cols[1].to_string(),
            cols[2].to_string(),
            cols[3].to_string(),
            cols[4].to_string(),
            cols[5].to_string(),
            cols[6].to_string(),
            cols[7].to_string(),
        ]);
    }
    let names: Vec<String> = name_set.into_iter().collect();
    if names.len() > 255 {
        return Err(io::Error::other("csl/terms.tsv: too many term names"));
    }
    let mut buf = Vec::new();
    for (i, tag) in by_tag.keys().enumerate() {
        if i > 0 {
            buf.push(b'\n');
        }
        buf.extend_from_slice(tag.as_bytes());
    }
    buf.push(0);
    for (i, name) in names.iter().enumerate() {
        if i > 0 {
            buf.push(b'\n');
        }
        buf.extend_from_slice(name.as_bytes());
    }
    buf.push(0);
    let mut col_name = Vec::new();
    let mut col_fm = Vec::new();
    let mut col_gm = Vec::new();
    let mut col_single = Vec::new();
    let mut col_mult = Vec::new();
    for rows in by_tag.values() {
        let count = u16::try_from(rows.len()).map_err(io::Error::other)?;
        buf.extend_from_slice(&count.to_le_bytes());
        for [name, form, single, multiple, gender, gender_form, matching] in rows {
            let nidx = names
                .binary_search(name)
                .map_err(|_| io::Error::other("missing name"))?;
            col_name.push(nidx as u8);
            let f: u8 = match form.as_str() {
                "long" => 0,
                "short" => 1,
                "verb" => 2,
                "verb-short" => 3,
                "symbol" => 4,
                other => return Err(io::Error::other(format!("bad form {other}"))),
            };
            let mm: u8 = if multiple.is_empty() {
                0
            } else if multiple == single {
                1
            } else {
                2
            };
            col_fm.push(f | (mm << 3));
            let enc_g = |s: &str| -> io::Result<u8> {
                match s {
                    "" => Ok(0),
                    "masculine" => Ok(1),
                    "feminine" => Ok(2),
                    other => Err(io::Error::other(format!("bad gender {other}"))),
                }
            };
            let m: u8 = match matching.as_str() {
                "" => 0,
                "last-digit" => 1,
                "last-two-digits" => 2,
                "whole-number" => 3,
                other => return Err(io::Error::other(format!("bad match {other}"))),
            };
            col_gm.push(enc_g(gender)? | (enc_g(gender_form)? << 2) | (m << 4));
            let sb = single.as_bytes();
            col_single.extend_from_slice(sb);
            col_single.push(0);
            if mm == 2 {
                let mb = multiple.as_bytes();
                let mut lcp = 0usize;
                let lim = sb.len().min(mb.len()).min(255);
                while lcp < lim && sb[lcp] == mb[lcp] {
                    lcp += 1;
                }
                // Ensure UTF-8 boundary for clean slicing in decoder
                while lcp > 0 && !single.is_char_boundary(lcp) {
                    lcp -= 1;
                }
                col_mult.push(lcp as u8);
                col_mult.extend_from_slice(&mb[lcp..]);
                col_mult.push(0);
            }
        }
    }
    buf.extend_from_slice(&col_name);
    buf.extend_from_slice(&col_fm);
    buf.extend_from_slice(&col_gm);
    buf.extend_from_slice(&col_single);
    buf.extend_from_slice(&col_mult);
    fs::write(out.join("csl-terms.zlib"), weavon_buildutil::zlib(&buf)?)
}

fn pack_cold_tables(data: &std::path::Path, out: &std::path::Path) -> io::Result<()> {
    let dir = data.join("cold");
    println!("cargo:rerun-if-changed=data/cold");
    let mut names: Vec<String> = Vec::new();
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| io::Error::other("non-UTF-8 cold table file name"))?;
        if !name.starts_with('.') && name.ends_with(".txt") {
            println!("cargo:rerun-if-changed=data/cold/{name}");
            names.push(name);
        }
    }
    names.sort_by(|a, b| {
        let group = |s: &str| -> u8 {
            if s.starts_with("odt_")
                || s.starts_with("docx_")
                || s.starts_with("pptx_")
                || s.starts_with("epub_")
            {
                0
            } else if s.ends_with("_languages.txt") {
                2
            } else if s.starts_with("cli_") || s.starts_with("srv_") {
                1
            } else {
                3
            }
        };
        (group(a), a).cmp(&(group(b), b))
    });
    let mut raw = Vec::new();
    let mut index = String::new();
    let mut slots = String::from("    0,\n");
    for (id, name) in names.iter().enumerate() {
        let stem = name.strip_suffix(".txt").unwrap_or(name);
        let const_name = stem.to_ascii_uppercase();
        let text = fs::read_to_string(dir.join(name))?.replace("\r\n", "\n");
        raw.extend_from_slice(text.as_bytes());
        let end = raw.len();
        writeln!(index, "pub const {const_name}: usize = {id};").map_err(io::Error::other)?;
        writeln!(slots, "    {end},").map_err(io::Error::other)?;
    }
    writeln!(index, "const UNCOMPRESSED_LEN: usize = {};", raw.len()).map_err(io::Error::other)?;
    writeln!(index, "static SLOTS: &[u32] = &[\n{slots}];").map_err(io::Error::other)?;
    let compressed = weavon_buildutil::zlib(&raw)?;
    fs::write(out.join("cold-tables.zlib"), &compressed)?;
    fs::write(out.join("cold-tables.rs"), &index)?;
    Ok(())
}
