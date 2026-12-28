//! PowerPoint presentations (MS-PPT). The `PowerPoint Document` stream has
//! one container for each slide, each notes page, and each master. The
//! persist directory gives the offset of each container.

mod record;
mod slide;
mod text;

use std::collections::BTreeMap;
use std::io::Write;
use std::rc::Rc;

use weavon_ast::{Attr, Block, Inline};
use weavon_plugin_kit::doc::{DocumentWriter, concat, words};
use weavon_plugin_kit::text::parse_number;
use weavon_plugin_kit::work::{Kept, can_hold, check_fuel, for_each, push};
use weavon_plugin_sdk::{Failure, fueled};

use crate::bytes::{index, u32_at, units};
use crate::charset::utf16;
use crate::container::Container;
use crate::symbol::SymbolFont;
use crate::{Budget, summary};

use record::{Record, find, kind, records};
use slide::Shapes;
use text::{Bullets, TextBodies, TextBody, TextContext, powerpoint_9_tag};

pub(crate) const STREAM: &str = "PowerPoint Document";
const CURRENT_USER: &str = "Current User";

struct Objects<'a> {
    stream: &'a [u8],
    offsets: Kept<BTreeMap<u32, u32>>,
    /// The bytes that the reader can still visit. The containers of a file
    /// do not overlap, so the size of the stream is enough for all of them.
    /// It also ends a chain of edits that is a cycle.
    left: usize,
}

impl<'a> Objects<'a> {
    /// Reads the persist directory of each edit from the last edit to the
    /// first one. The first offset that the reader finds for an identifier
    /// is the current offset. Returns the directory and the document.
    fn open(stream: &'a [u8], current_user: &[u8]) -> Result<(Self, &'a [u8]), Failure> {
        const ENCRYPTED: u32 = 0xF3D1_C4DF;
        const ENCRYPTED_EDIT_LEN: usize = 0x20;
        let user = find(current_user, kind::CURRENT_USER_ATOM)?.ok_or(Failure::Malformed)?;
        if u32_at(user, 4) == Some(ENCRYPTED) {
            return Err(Failure::Encrypted);
        }
        let mut objects = Objects {
            stream,
            offsets: Kept::default(),
            left: stream.len(),
        };
        let mut offset = u32_at(user, 8).ok_or(Failure::Malformed)?;
        let mut document = None;
        loop {
            let edit = objects.record(offset, kind::USER_EDIT_ATOM)?;
            if edit.len() >= ENCRYPTED_EDIT_LEN {
                return Err(Failure::Encrypted);
            }
            let field = |at| u32_at(edit, at).ok_or(Failure::Malformed);
            objects.directory(field(12)?)?;
            document = document.or(Some(field(16)?));
            let previous = field(8)?;
            if previous == 0 {
                break;
            }
            offset = previous;
        }
        let document = document.ok_or(Failure::Malformed)?;
        let document = objects.get(document, &[kind::DOCUMENT])?;
        Ok((objects, document.ok_or(Failure::Malformed)?.body))
    }

    fn visit(&mut self, offset: u32) -> Result<Record<'a>, Failure> {
        check_fuel(0)?;
        let record = Record::at(self.stream, index(offset)).ok_or(Failure::Malformed)?;
        let left = self.left.checked_sub(record.body.len());
        self.left = left.ok_or(Failure::Malformed)?;
        Ok(record)
    }

    fn record(&mut self, offset: u32, kind: u16) -> Result<&'a [u8], Failure> {
        let record = self.visit(offset)?;
        (record.kind == kind)
            .then_some(record.body)
            .ok_or(Failure::Malformed)
    }

    fn directory(&mut self, offset: u32) -> Result<(), Failure> {
        let body = self.record(offset, kind::PERSIST_DIRECTORY_ATOM)?;
        let (words, _) = body.as_chunks();
        let mut words = words.iter().map(|&word| u32::from_le_bytes(word));
        while let Some(entry) = words.next() {
            let (first, count) = (entry & 0xF_FFFF, entry >> 20);
            for id in first..first + count {
                check_fuel(0)?;
                let offset = words.next().ok_or(Failure::Malformed)?;
                self.offsets.entry(id).or_insert(offset);
            }
        }
        Ok(())
    }

    fn get(&mut self, id: u32, kinds: &[u16]) -> Result<Option<Record<'a>>, Failure> {
        let Some(&offset) = self.offsets.get(&id) else {
            return Ok(None);
        };
        let record = self.visit(offset)?;
        Ok(Some(record).filter(|record| kinds.contains(&record.kind)))
    }
}

struct Page<'a> {
    persist: u32,
    slide: u32,
    outline: Kept<Vec<Option<TextBody<'a>>>>,
}

#[derive(Default)]
struct Pages<'a> {
    slides: Kept<Vec<Page<'a>>>,
    masters: Kept<Vec<Page<'a>>>,
    notes: Kept<Vec<Page<'a>>>,
}

impl<'a> Pages<'a> {
    fn read(document: &'a [u8]) -> Result<Self, Failure> {
        let mut pages = Pages::default();
        for record in records(document) {
            let record = record?;
            if record.kind != kind::SLIDE_LIST_WITH_TEXT {
                continue;
            }
            let list = page_list(record.body)?;
            match record.instance {
                0 => pages.slides = list,
                1 => pages.masters = list,
                2 => pages.notes = list,
                _ => {}
            }
        }
        Ok(pages)
    }
}

fn page_list(list: &[u8]) -> Result<Kept<Vec<Page<'_>>>, Failure> {
    let mut pages = Kept::<Vec<Page<'_>>>::default();
    let mut texts = TextBodies::default();
    for record in records(list) {
        check_fuel(0)?;
        let record = record?;
        if record.kind == kind::SLIDE_PERSIST_ATOM {
            let field = |at| u32_at(record.body, at).ok_or(Failure::Malformed);
            let page = Page {
                persist: field(0)?,
                slide: field(12)?,
                outline: Kept::default(),
            };
            finish_outline(&mut pages, std::mem::take(&mut texts))?;
            push(&mut pages, page)?;
        } else if !pages.is_empty() {
            texts.record(record)?;
        }
    }
    finish_outline(&mut pages, texts)?;
    Ok(pages)
}

/// Gives the last page the texts that come after its record.
fn finish_outline<'a>(pages: &mut [Page<'a>], texts: TextBodies<'a>) -> Result<(), Failure> {
    let Some(page) = pages.last_mut() else {
        return Ok(());
    };
    for_each(Kept::into_inner(texts.finish()), |text| {
        check_fuel(0)?;
        push(&mut page.outline, Some(text))
    })
}

/// The place of each slide from its identifier.
fn slide_numbers(slides: &[Page<'_>]) -> Kept<BTreeMap<u32, usize>> {
    let slides = fueled(slides).map(|page| page.slide);
    let mut numbers = Kept::<BTreeMap<_, _>>::default();
    // `collect` sorts all the slides after the last question to the host.
    numbers.extend(slides.zip(0..));
    numbers
}

fn read_outline_numbering<'a>(document: &'a [u8], slides: &mut [Page<'a>]) -> Result<(), Failure> {
    let Some(list) = find(document, kind::LIST)? else {
        return Ok(());
    };
    let Some(tag) = powerpoint_9_tag(list)? else {
        return Ok(());
    };
    let Some(entries) = find(tag, kind::OUTLINE_TEXT_PROPS_9)? else {
        return Ok(());
    };
    let numbers = slide_numbers(slides);
    let mut target = None;
    for record in records(entries) {
        let record = record?;
        match record.kind {
            kind::OUTLINE_TEXT_PROPS_HEADER_9_ATOM => {
                let slide = u32_at(record.body, 0).and_then(|slide| numbers.get(&slide));
                target = slide.map(|&slide| (slide, usize::from(record.instance)));
            }
            kind::STYLE_TEXT_PROP_9_ATOM => {
                let text = target.take().and_then(|(slide, text)| {
                    let outline = &mut slides.get_mut(slide)?.outline;
                    outline.get_mut(text)?.as_mut()
                });
                if let Some(text) = text {
                    text.numbering = record.body;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn read_links(
    document: &[u8],
    slides: &[Page<'_>],
) -> Result<Kept<BTreeMap<u32, Rc<str>>>, Failure> {
    const UNITS_PER_BYTE: u64 = 60;
    const TARGET: u16 = 1;
    const LOCATION: u16 = 3;
    let mut links = Kept::<BTreeMap<_, _>>::default();
    let Some(objects) = find(document, kind::EXTERNAL_OBJECTS)? else {
        return Ok(links);
    };
    let numbers = slide_numbers(slides);
    for object in records(objects) {
        let object = object?;
        if object.kind != kind::EXTERNAL_HYPERLINK {
            continue;
        }
        let mut id = None;
        let (mut target, mut location) = (String::new(), String::new());
        for record in records(object.body) {
            let record = record?;
            match (record.kind, record.instance) {
                (kind::EXTERNAL_HYPERLINK_ATOM, _) => id = u32_at(record.body, 0),
                (kind::C_STRING, TARGET) => target = utf16(units(record.body)),
                (kind::C_STRING, LOCATION) => location = utf16(units(record.body)),
                _ => {}
            }
        }
        check_fuel((target.len() + location.len()) as u64 * UNITS_PER_BYTE)?;
        let slide = location.split(',').next().and_then(parse_number);
        let slide = slide.and_then(|id: u32| numbers.get(&id));
        let url = match (target.is_empty(), slide) {
            (true, Some(slide)) => format!("#{}", slide_id(slide + 1)),
            (true, None) => continue,
            (false, _) if location.is_empty() || target.contains('#') => target,
            (false, _) => concat(&[&target, "#", &location]),
        };
        if !can_hold(url.len()) {
            return Err(Failure::Limit);
        }
        links.extend(id.map(|id| (id, url.into())));
    }
    Ok(links)
}

fn slide_id(number: usize) -> String {
    format!("slide-{number}")
}

fn read_fonts(environment: &[u8]) -> Result<Vec<SymbolFont>, Failure> {
    const NAME: usize = 64;
    let mut fonts = Vec::new();
    for record in records(find(environment, kind::FONT_COLLECTION)?.unwrap_or_default()) {
        let record = record?;
        if record.kind == kind::FONT_ENTITY_ATOM {
            let name = record.body.get(..NAME).unwrap_or(record.body);
            let name = utf16(units(name).take_while(|&unit| unit != 0));
            push(&mut fonts, SymbolFont::from_name(&name))?;
        }
    }
    Ok(fonts)
}

/// Reads the bullets of each main master. A title master has the bullets of
/// its main master.
fn read_masters(
    objects: &mut Objects<'_>,
    masters: &[Page<'_>],
) -> Result<Kept<BTreeMap<u32, Rc<Bullets>>>, Failure> {
    let mut bullets = Kept::<BTreeMap<_, _>>::default();
    let mut title_masters = Vec::new();
    for master in masters {
        let kinds = [kind::MAIN_MASTER, kind::SLIDE];
        let Some(record) = objects.get(master.persist, &kinds)? else {
            continue;
        };
        if record.kind == kind::MAIN_MASTER {
            bullets.insert(master.slide, Rc::new(Bullets::read(record.body)?));
        } else {
            let main = SlideAtom::read(record.body)?.master;
            push(&mut title_masters, (master.slide, main))?;
        }
    }
    for (title, main) in fueled(title_masters) {
        if let Some(main) = bullets.get(&main).cloned() {
            bullets.insert(title, main);
        }
    }
    Ok(bullets)
}

struct SlideAtom {
    master: u32,
    notes: u32,
}

impl SlideAtom {
    fn read(slide: &[u8]) -> Result<Self, Failure> {
        let atom = find(slide, kind::SLIDE_ATOM)?;
        atom.and_then(|atom| {
            Some(SlideAtom {
                master: u32_at(atom, 12)?,
                notes: u32_at(atom, 16)?,
            })
        })
        .ok_or(Failure::Malformed)
    }
}

pub(crate) fn write(container: &Container<'_>, out: &mut dyn Write) -> Result<(), Failure> {
    let current_user = container.stream(CURRENT_USER)?;
    let stream = container.stream(STREAM)?;
    let (mut objects, document) = Objects::open(&stream, &current_user)?;
    let mut pages = Pages::read(document)?;
    read_outline_numbering(document, &mut pages.slides)?;
    let links = read_links(document, &pages.slides)?;
    let environment = find(document, kind::ENVIRONMENT)?.unwrap_or_default();
    let default_bullets = Bullets::read(environment)?;
    let fonts = read_fonts(environment)?;
    let masters = read_masters(&mut objects, &pages.masters)?;
    let mut notes = Kept::<BTreeMap<_, _>>::default();
    // `collect` sorts all the notes after the last question to the host.
    notes.extend(fueled(pages.notes.iter()).map(|page| (page.slide, page.persist)));

    let mut budget = Budget::new();
    let meta = summary::read(container)?;
    let mut doc = DocumentWriter::start(out, meta)?;
    for (slide_number, page) in (1..).zip(pages.slides.iter_mut()) {
        let slide = objects.get(page.persist, &[kind::SLIDE])?;
        let slide = slide.ok_or(Failure::Malformed)?.body;
        let atom = SlideAtom::read(slide)?;
        let context = TextContext {
            bullets: [
                masters.get(&atom.master).map(|bullets| &**bullets),
                Some(&default_bullets),
            ],
            links: &links,
            fonts: &fonts,
            slide_number,
        };
        let mut shapes = Shapes::read(slide, &mut page.outline)?;
        let title = shapes.take_title(&context, &mut budget)?;
        let title = title.unwrap_or_else(|| words(&format!("Slide {slide_number}")));
        doc.block(heading(slide_number, title))?;
        doc.blocks(shapes.blocks(&context, &mut budget)?)?;
        let Some(&persist) = notes.get(&atom.notes) else {
            continue;
        };
        if let Some(notes) = objects.get(persist, &[kind::NOTES])? {
            let mut shapes = Shapes::read(notes.body, &mut [])?;
            shapes.retain_notes();
            let blocks = shapes.blocks(&context, &mut budget)?;
            if !blocks.is_empty() {
                let class = Attr::new("", vec!["notes".into()], Vec::new());
                doc.block(Block::div(class, blocks))?;
            }
        }
    }
    doc.finish()
}

fn heading(slide_number: usize, title: Vec<Inline>) -> Block {
    Block::header(
        2,
        Attr::new(slide_id(slide_number), Vec::new(), Vec::new()),
        title,
    )
}
