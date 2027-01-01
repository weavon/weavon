use std::collections::BTreeSet;
use std::io;
use std::path::Path;

use super::texts::Texts;

const NUMBER_BASE: usize = '!' as usize;

pub(super) fn pack(data: &Path, full_locales: bool, texts: &mut Texts) -> io::Result<()> {
    let locales = table::<6>(data, "locales", full_locales)?;
    let terms = table::<9>(data, "terms", full_locales)?;
    for [tag, .., source] in &terms {
        if !locales.iter().any(|[locale, ..]| locale == tag) {
            return Err(io::Error::other(format!("a term has no locale {tag}")));
        }
        if !matches!(
            source.as_str(),
            "linguistic" | "style-manual" | "observed" | "cldr"
        ) {
            return Err(io::Error::other(format!("a term has the source {source}")));
        }
    }
    let attributes: io::Result<BTreeSet<String>> = terms.iter().map(term_attributes).collect();
    let attributes: Vec<String> = attributes?.into_iter().collect();
    let numeric = locales
        .iter()
        .find(|[tag, ..]| tag == "en-US")
        .map(|[_, _, _, _, numeric, _]| numeric.as_str())
        .ok_or_else(|| io::Error::other("the locale en-US is missing"))?;

    let style = super::read(&data.join("csl/weavon-author-date.csl"))?;
    let tags: Vec<&str> = locales.iter().map(|[tag, ..]| tag.as_str()).collect();
    let heads: io::Result<Vec<String>> =
        locales.iter().map(|locale| head(locale, numeric)).collect();
    let mut group = vec![
        style,
        tags.join("\n"),
        heads?.join("\n"),
        attributes.join("\n"),
    ];
    for locale in &locales {
        let mut keys = String::new();
        let mut cells = String::new();
        for term in terms.iter().filter(|[tag, ..]| *tag == locale[0]) {
            let term_attributes = term_attributes(term)?;
            let line = attributes.partition_point(|line| *line < term_attributes);
            keys.push(number_char(line)?);
            cells.push('\n');
            cells.push_str(&term_cell(term)?);
        }
        group.push(keys + &cells);
    }
    let first = texts.stage(&group)?;
    for (index, name) in [
        "CSL_STYLE",
        "CSL_TAGS",
        "CSL_HEADS",
        "CSL_ATTRIBUTES",
        "CSL_TERMS",
    ]
    .into_iter()
    .enumerate()
    {
        texts.number(name, first + index);
    }
    texts.number("CSL_NUMBER_BASE", NUMBER_BASE);
    Ok(())
}

fn table<const N: usize>(data: &Path, name: &str, full: bool) -> io::Result<Vec<[String; N]>> {
    let read = |name: &str| -> io::Result<Vec<[String; N]>> {
        let text = super::read(&data.join(format!("csl/{name}.tsv")))?;
        let rows = text.lines().skip(1).map(|line| {
            let cells: Vec<String> = line.split('\t').map(String::from).collect();
            cells
                .try_into()
                .map_err(|_| io::Error::other(format!("csl/{name}.tsv: bad row {line:?}")))
        });
        rows.collect()
    };
    let mut rows = read(name)?;
    if full {
        let extended = read(&format!("{name}-extended"))?;
        let replaced: BTreeSet<String> = extended.iter().map(|row| row[0].clone()).collect();
        rows.retain(|row| !replaced.contains(&row[0]));
        rows.extend(extended);
    }
    rows.sort_by(|a, b| a[0].cmp(&b[0]));
    Ok(rows)
}

fn term_attributes(term: &[String; 9]) -> io::Result<String> {
    let [_, name, form, _, _, gender, gender_form, matching, _] = term;
    let mut out = String::new();
    for (name, value) in [
        ("name", name),
        ("form", form),
        ("gender", gender),
        ("gender-form", gender_form),
        ("match", matching),
    ] {
        out += &attribute(name, value)?;
    }
    Ok(out)
}

fn number_char(number: usize) -> io::Result<char> {
    u32::try_from(NUMBER_BASE + number)
        .ok()
        .and_then(char::from_u32)
        .ok_or_else(|| io::Error::other(format!("no character for {number}")))
}

fn term_cell(term: &[String; 9]) -> io::Result<String> {
    let [_, name, _, single, multiple, ..] = term;
    if multiple.is_empty() {
        return Ok(single.clone());
    }
    let mut shared = 0;
    let page_labels_borrows_the_plural = name == "page";
    if !page_labels_borrows_the_plural {
        let pairs = single.chars().zip(multiple.chars());
        shared = pairs
            .take_while(|(a, b)| a == b)
            .map(|(c, _)| c.len_utf8())
            .sum();
    }
    let dropped = number_char(single.len() - shared)?;
    Ok(format!("{single}\t{dropped}{}", &multiple[shared..]))
}

fn head(locale: &[String; 6], fallback: &str) -> io::Result<String> {
    let [_, quote, ordinal, text, numeric, _] = locale;
    // CSL locale files require a date format. Page-only locales use the
    // numeric format of the fallback locale.
    let numeric = if numeric.is_empty() {
        fallback
    } else {
        numeric
    };
    Ok(format!(
        "\"><style-options{}{}/>{}{}<terms>",
        attribute("punctuation-in-quote", quote)?,
        attribute("limit-day-ordinals-to-day-1", ordinal)?,
        date("text", text)?,
        date("numeric", numeric)?,
    ))
}

fn date(form: &str, pattern: &str) -> io::Result<String> {
    if pattern.is_empty() {
        return Ok(String::new());
    }
    let bad = || io::Error::other(format!("bad date format {pattern:?}"));
    let (prefix, parts) = pattern.split_once('{').ok_or_else(bad)?;
    let mut prefix = attribute("prefix", prefix)?;
    let mut out = format!("<date form=\"{form}\">");
    for part in parts.split('{') {
        let (definition, suffix) = part.split_once('}').ok_or_else(bad)?;
        let (name, form) = definition.split_once(':').unwrap_or((definition, ""));
        out += &format!(
            "<date-part name=\"{name}\"{}{}{}/>",
            attribute("form", form)?,
            std::mem::take(&mut prefix),
            attribute("suffix", suffix)?,
        );
    }
    out += "</date>";
    Ok(out)
}

fn attribute(name: &str, value: &str) -> io::Result<String> {
    if value.contains(['&', '<', '>', '"', '\'']) {
        return Err(io::Error::other(format!("{name}={value:?} has markup")));
    }
    if value.is_empty() {
        return Ok(String::new());
    }
    Ok(format!(" {name}=\"{value}\""))
}
