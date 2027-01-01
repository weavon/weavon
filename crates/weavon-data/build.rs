//! Compresses the embedded data files in groups.

#[path = "build/csl.rs"]
mod csl;
#[path = "build/fonts.rs"]
mod fonts;
#[path = "build/texts.rs"]
mod texts;

use std::path::{Path, PathBuf};
use std::{env, fs, io};

use texts::{Texts, similar_together};

fn main() -> io::Result<()> {
    let manifest = env::var_os("CARGO_MANIFEST_DIR")
        .ok_or_else(|| io::Error::other("CARGO_MANIFEST_DIR is missing"))?;
    let data = PathBuf::from(manifest).join("data");
    println!("cargo:rerun-if-changed=data");
    let out = PathBuf::from(
        env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("OUT_DIR is missing"))?,
    );
    let font_files: io::Result<Vec<Vec<u8>>> = fonts::FILES
        .iter()
        .map(|path| fs::read(data.join(path)))
        .collect();
    fs::write(out.join("fonts-bundle.lzma"), fonts::pack(&font_files?)?)?;

    let mut texts = Texts::default();
    pack_files(&data, &mut texts)?;
    let full_locales = env::var_os("CARGO_FEATURE_FULL_CSL_LOCALES").is_some();
    csl::pack(&data, full_locales, &mut texts)?;
    pack_labels(&data, &mut texts)?;
    let cold_ids = pack_cold_tables(&data, &mut texts)?;
    pack_font_tables(&data, &mut texts)?;
    fs::write(out.join("cold-tables.rs"), cold_ids)?;
    fs::write(out.join("texts.rs"), texts.index())?;
    fs::write(out.join("texts.lzma"), &texts.blob)
}

/// These tables have their own group, because a conversion with an Office font reads them.
fn pack_font_tables(data: &Path, texts: &mut Texts) -> io::Result<()> {
    let packs = read(&data.join("font_packs.tsv"))?;
    let office = read(&data.join("office_fonts.tsv"))?;
    let first = texts.add(&[packs, office])?;
    texts.number("FONT_PACKS", first);
    texts.number("OFFICE_FONTS", first + 1);
    Ok(())
}

fn read(path: &Path) -> io::Result<String> {
    Ok(fs::read_to_string(path)?.replace("\r\n", "\n"))
}

fn file_names(dir: &Path) -> io::Result<Vec<String>> {
    let mut names = Vec::new();
    for entry in fs::read_dir(dir)? {
        let name = entry?
            .file_name()
            .into_string()
            .map_err(|name| io::Error::other(format!("file name is not UTF-8: {name:?}")))?;
        if !name.starts_with('.') {
            names.push(name);
        }
    }
    names.sort();
    Ok(names)
}

const DEFAULT_TEMPLATE_MARK: &str = "=";

fn pack_files(data: &Path, texts: &mut Texts) -> io::Result<()> {
    let mut paths = ["creole.lua", "dzslides/template.html", "init.lua"]
        .map(String::from)
        .to_vec();
    for name in file_names(&data.join("templates"))? {
        paths.push(format!("templates/{name}"));
    }
    paths.sort();
    let mut files = Vec::with_capacity(paths.len());
    for path in &paths {
        let name = path.replace("templates/default.", DEFAULT_TEMPLATE_MARK);
        files.push((name, read(&data.join(path))?));
    }
    let (names, mut files) = similar_together(files);
    let aliases = read(&data.join("babel_aliases.tsv"))?;
    files.extend(aliases.split_once('\n').map(|(_, rows)| rows.to_string()));
    texts.add(&files)?;
    texts.list("FILES", &names);
    texts.list("DEFAULT_TEMPLATE_MARK", &[DEFAULT_TEMPLATE_MARK]);
    texts.number("BABEL_ALIASES", names.len());
    Ok(())
}

fn pack_labels(data: &Path, texts: &mut Texts) -> io::Result<()> {
    let table = read(&data.join("terms.tsv"))?;
    type Labels<'a> = (&'a str, Vec<&'a str>, Vec<&'a str>);
    let mut tags: Vec<Labels> = Vec::new();
    for row in table.lines().skip(1) {
        let cells: Vec<&str> = row.split('\t').collect();
        let &[tag, term, value] = &cells[..] else {
            return Err(io::Error::other(format!("terms.tsv: bad row {row:?}")));
        };
        match tags.last_mut() {
            Some((last, terms, values)) if *last == tag => {
                terms.push(term);
                values.push(value);
            }
            _ => tags.push((tag, vec![term], vec![value])),
        }
    }
    let terms = tags
        .first()
        .map(|(_, terms, _)| terms.clone())
        .unwrap_or_default();
    let unique: std::collections::BTreeSet<String> = tags
        .iter()
        .map(|(tag, ..)| tag.to_ascii_lowercase())
        .collect();
    if unique.len() != tags.len() || tags.iter().any(|(_, other, _)| *other != terms) {
        return Err(io::Error::other(
            "terms.tsv: a tag occurs in two places or has other terms",
        ));
    }
    let labels = tags
        .iter()
        .map(|(tag, _, values)| (*tag, values.join("\n")));
    let (tags, values) = similar_together(labels.collect());
    let first = texts.add(&values)?;
    texts.number("LABELS", first);
    texts.number("LABEL_TAG_COUNT", tags.len());
    texts.list("LABEL_TAGS", &tags);
    texts.list("LABEL_TERMS", &terms);
    Ok(())
}

fn pack_cold_tables(data: &Path, texts: &mut Texts) -> io::Result<String> {
    let dir = data.join("cold");
    let mut names = file_names(&dir)?;
    names.retain(|name| name.ends_with(".txt"));
    let mut ids = String::new();
    let mut tables = Vec::with_capacity(names.len() + 1);
    for name in names {
        let text = read(&dir.join(&name))?;
        if name == "citeproc_var_types.txt" {
            let mut index = Vec::new();
            let mut offset = 0;
            for row in text.split_inclusive('\n') {
                let Some((key, kind)) = row.trim_end().split_once('\t') else {
                    return Err(io::Error::other("invalid CSL variable"));
                };
                let [kind] = kind.as_bytes() else {
                    return Err(io::Error::other("invalid CSL variable type"));
                };
                index.push((key, offset, key.len(), *kind));
                offset += row.len();
            }
            index.sort_unstable();
            ids += "const VARIABLE_INDEX: &[(u16, u8, u8)] = &[";
            for (_, start, len, kind) in index {
                ids += &format!("({start},{len},{kind}),");
            }
            ids += "];\n";
        }
        tables.push((name, text));
    }
    let (actions, redirects) = weavon_buildutil::cli_spec::shared()?;
    tables.push(("COMMAND_REDIRECTS".to_owned(), redirects));
    let (ordered, tables) = similar_together(tables);
    let first = texts.add(&tables)?;
    texts.number("COLD", first);
    ids += &format!("pub const COMMAND_ACTIONS: &str = {actions:?};\n");
    for (id, name) in ordered.iter().enumerate() {
        let name = name.trim_end_matches(".txt").to_ascii_uppercase();
        ids += &format!("pub const {name}: usize = {id};\n");
    }
    Ok(ids)
}
