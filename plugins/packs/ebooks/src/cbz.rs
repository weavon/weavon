use weavon_archive::xml::XmlElement;
use weavon_ast::{Attr, Block, Caption, Inline, Meta, MetaValue, Target};
use weavon_plugin_kit::compare;
use weavon_plugin_kit::doc::{DocumentWriter, copy, meta_text, words};
use weavon_plugin_kit::text::split;
use weavon_plugin_kit::work::{Kept, collect, for_each, push, sort_by};
use weavon_plugin_kit::zip::{Archive, Entry};
use weavon_plugin_sdk::{Failure, Output, fueled, proceed};

use crate::meta::insert_values;
use crate::{MAX_XML_BYTES, xml};

const COMIC_INFO: &str = "comicinfo.xml";
const IMAGE_EXTENSIONS: [&str; 6] = ["jpg", "jpeg", "png", "webp", "gif", "avif"];
const TEXT_FIELDS: [(&str, &str); 6] = [
    ("Title", "title"),
    ("Series", "series"),
    ("Number", "number"),
    ("Volume", "volume"),
    ("Summary", "summary"),
    ("Publisher", "publisher"),
];
const LIST_FIELDS: [(&str, &str); 2] = [("Writer", "author"), ("Genre", "genre")];

fn is_visible(name: &str) -> bool {
    name.split('/')
        .all(|part| !part.is_empty() && !part.starts_with('.'))
}

fn is_page(entry: &Entry) -> bool {
    let extension = entry.name.rsplit_once('.').map(|(_, extension)| extension);
    is_visible(&entry.name)
        && extension.is_some_and(|extension| {
            IMAGE_EXTENSIONS
                .iter()
                .any(|image| image.eq_ignore_ascii_case(extension))
        })
}

/// The bytes that put `name` in its place in the order of the pages. This order compares a
/// number by its value and a letter with no regard to its case.
fn natural_key(name: &str) -> Vec<u8> {
    let mut key = Vec::with_capacity(name.len() * 2);
    let mut rest = name;
    while let Some(first) = rest.chars().next() {
        let is_digit = |c: char| c.is_ascii_digit();
        let len = if is_digit(first) {
            let len = rest.find(|c| !is_digit(c)).unwrap_or(rest.len());
            let digits = rest[..len].trim_start_matches('0');
            key.push(b'0');
            key.extend_from_slice(&(digits.len() as u32).to_be_bytes());
            key.extend_from_slice(digits.as_bytes());
            len
        } else {
            let lower = first.to_lowercase().next().unwrap_or(first);
            key.extend_from_slice(lower.encode_utf8(&mut [0; 4]).as_bytes());
            first.len_utf8()
        };
        rest = &rest[len..];
    }
    key
}

/// A page and the key that gives its place.
type Page<'e> = (Vec<u8>, &'e Entry);

/// The entries that are pages, in the order of their names, while the run has fuel.
fn pages(entries: &[Entry]) -> Result<Kept<Vec<Page<'_>>>, Failure> {
    const UNITS_PER_NAME_BYTE: u64 = 350;
    /// To compare two pages, and one byte of their keys and names.
    const UNITS_PER_COMPARE: u64 = 300;
    const UNITS_PER_COMPARED_BYTE: usize = 3;
    let mut pages = Kept::new(Vec::new());
    let mut bytes = 0;
    for entry in entries {
        if !proceed(entry.name.len() as u64 * UNITS_PER_NAME_BYTE) {
            break;
        }
        if is_page(entry) {
            let key = natural_key(&entry.name);
            bytes += key.len() + entry.name.len();
            push(&mut pages, (key, entry))?;
        }
    }
    let mean = bytes.checked_div(pages.len()).unwrap_or_default();
    let units = UNITS_PER_COMPARE + (mean * UNITS_PER_COMPARED_BYTE) as u64;
    sort_by(&mut pages, units, |a, b| {
        let names = || compare(a.1.name.as_bytes(), b.1.name.as_bytes());
        compare(&a.0, &b.0).then_with(names)
    });
    Ok(pages)
}

fn comic_info(entries: &[Entry]) -> Result<Option<usize>, Failure> {
    let depth = |entry: &Entry| {
        let (folder, file) = entry.name.rsplit_once('/').unwrap_or(("", &entry.name));
        let at_top = folder.is_empty();
        let in_folder = !at_top && !folder.contains('/');
        let found = file.eq_ignore_ascii_case(COMIC_INFO) && is_visible(&entry.name);
        (found && (at_top || in_folder)).then_some(at_top)
    };
    let mut top = None;
    let mut nested = Vec::new();
    for (index, entry) in fueled(entries).enumerate() {
        match depth(entry) {
            Some(true) => top = top.or(Some(index)),
            Some(false) => nested.push(index),
            None => {}
        }
    }
    match (top, nested.as_slice()) {
        (Some(index), _) => Ok(Some(index)),
        (None, []) => Ok(None),
        (None, [index]) => Ok(Some(*index)),
        (None, _) => Err(Failure::Malformed),
    }
}

#[derive(Default)]
struct ComicInfo {
    meta: Kept<Meta>,
    bookmarks: Kept<Vec<(usize, String)>>,
}

fn child_text(root: &XmlElement, local: &str) -> Option<String> {
    Some(xml::text(xml::child(root, local)?)).filter(|text| !text.is_empty())
}

fn read_comic_info(root: &XmlElement) -> Result<ComicInfo, Failure> {
    if root.name.local != "ComicInfo" {
        return Err(Failure::Malformed);
    }
    let mut info = ComicInfo::default();
    let ComicInfo { meta, bookmarks } = &mut info;
    for (element, key) in TEXT_FIELDS {
        if let Some(value) = child_text(root, element).as_deref().and_then(meta_text) {
            meta.insert(key, value);
        }
    }
    for (element, key) in LIST_FIELDS {
        let text = child_text(root, element).unwrap_or_default();
        let values = collect(split(&text, ",").filter_map(meta_text).map(Ok))?;
        insert_values(meta, key, values);
    }
    if let Some(language) = child_text(root, "LanguageISO") {
        meta.insert("lang", MetaValue::MetaString(language.into()));
    }
    let date: Vec<String> = ["Year", "Month", "Day"]
        .into_iter()
        .map_while(|part| {
            const UNITS_PER_DIGIT: u64 = 40;
            let text = child_text(root, part)?;
            let has_fuel = proceed(text.len() as u64 * UNITS_PER_DIGIT);
            has_fuel.then(|| text.parse::<u16>().ok()).flatten()
        })
        .enumerate()
        .map(|(index, value)| match index {
            0 => format!("{value:04}"),
            _ => format!("{value:02}"),
        })
        .collect();
    if !date.is_empty() {
        meta.insert("date", MetaValue::MetaString(date.join("-").into()));
    }
    if let Some(count) = child_text(root, "PageCount") {
        meta.insert("page-count", MetaValue::MetaString(count.into()));
    }
    let pages = xml::child(root, "Pages").into_iter();
    for page in pages.flat_map(|pages| xml::children(pages, "Page")) {
        const UNITS_PER_BYTE: u64 = 40;
        let image = xml::attr(page, "Image").unwrap_or_default();
        let bookmark = xml::attr(page, "Bookmark").unwrap_or_default();
        if !proceed((image.len() + bookmark.len()) as u64 * UNITS_PER_BYTE) {
            break;
        }
        let bookmark = bookmark.trim();
        if let Ok(image) = image.parse::<usize>()
            && !bookmark.is_empty()
        {
            push(bookmarks, (image, copy(bookmark)))?;
        }
    }
    sort_by(bookmarks, 100, |(a, _), (b, _)| a.cmp(b));
    Ok(info)
}

fn page_figure(number: usize, path: &str) -> Block {
    let label = format!("Page {number}");
    let image = Inline::image(Attr::default(), words(&label), Target::new(copy(path), ""));
    Block::figure(
        Attr::new(format!("page-{number}"), Vec::new(), Vec::new()),
        Caption {
            short: None,
            long: vec![Block::Plain(words(&label))],
        },
        vec![Block::Plain(vec![image])],
    )
}

pub(crate) fn write(mut archive: Archive<'_>, output: &mut Output) -> Result<(), Failure> {
    let entries = archive.entries();
    let pages = pages(entries)?;
    if pages.iter().any(|(_, entry)| entry.is_encrypted()) {
        return Err(Failure::Encrypted);
    }
    let names = fueled(pages.iter()).map(|(_, entry)| copy(&entry.name));
    let paths: Kept<Vec<String>> = Kept::new(names.collect());
    let ComicInfo {
        mut meta,
        bookmarks,
    } = match comic_info(entries)? {
        Some(index) => read_comic_info(xml::parse(&archive.read(index, MAX_XML_BYTES)?)?.root())?,
        None if paths.is_empty() => return Err(Failure::UnknownFormat),
        None => ComicInfo::default(),
    };
    if meta.get("page-count").is_none() {
        meta.insert(
            "page-count",
            MetaValue::MetaString(paths.len().to_string().into()),
        );
    }
    let mut doc = DocumentWriter::start(output, meta)?;
    let mut bookmarks = bookmarks.iter().peekable();
    for_each(paths.iter().enumerate(), |(index, path)| {
        while let Some((_, title)) = bookmarks.next_if(|(image, _)| *image <= index) {
            doc.block(Block::header(2, Attr::default(), words(title)))?;
        }
        doc.block(page_figure(index + 1, path))
    })?;
    doc.finish()
}

#[cfg(test)]
mod tests {
    use super::natural_key;

    #[test]
    fn natural_order_compares_numbers_by_value() {
        let mut names = [
            "page10.jpg",
            "Page2.jpg",
            "page1.jpg",
            "page01.jpg",
            "ch2/p1.jpg",
            "ch10/p1.jpg",
            "page.jpg",
        ];
        names.sort_by_key(|name| (natural_key(name), *name));
        assert_eq!(
            names,
            [
                "ch2/p1.jpg",
                "ch10/p1.jpg",
                "page.jpg",
                "page01.jpg",
                "page1.jpg",
                "Page2.jpg",
                "page10.jpg"
            ]
        );
        let is_before = |a, b| natural_key(a) < natural_key(b);
        assert!(is_before("a", "a1") && is_before("a!", "a1") && is_before("a1", "aB"));
        assert!(is_before("a9", "a10") && is_before("a10b", "a10C"));
        assert_eq!(natural_key("A007"), natural_key("a7"));
    }
}
