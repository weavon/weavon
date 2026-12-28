//! The pages of a PDF file that `\pdfximage` includes. The reader finds each
//! object by a walk over the file, so it does not need the cross-reference
//! table.

use std::io::Read;
use std::rc::Rc;

use flate2::bufread::ZlibDecoder;

use crate::budget::MeteredVec;
use crate::engine::{Engine, Run};
use crate::files::BYTES_PER_STEP;
use crate::values::{Value, entry, first_value, token_size};

const MAX_OBJECT_BYTES: usize = 1 << 20;

/// The boxes of a page in points of PDF, as the left, lower, right and upper
/// side.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct PageBoxes {
    pub(super) media: [f64; 4],
    pub(super) crop: Option<[f64; 4]>,
    pub(super) bleed: Option<[f64; 4]>,
    pub(super) trim: Option<[f64; 4]>,
    pub(super) art: Option<[f64; 4]>,
    pub(super) rotation: u16,
}

#[derive(Debug, Clone, Copy)]
struct Found {
    number: u32,
    stream: Option<u32>,
    start: u32,
    end: u32,
}

pub(super) struct PdfFile<'a> {
    bytes: &'a [u8],
    streams: Vec<MeteredVec<u8>>,
    /// The objects in the order of their numbers. The last object with a number
    /// is the correct one.
    objects: MeteredVec<Found>,
    root: i32,
}

#[derive(Debug, Clone, Default)]
struct Inherited {
    media: Option<[f64; 4]>,
    crop: Option<[f64; 4]>,
    rotation: Option<f64>,
}

/// Returns the first place of one of the words, and this word.
fn find<'w>(bytes: &[u8], words: &[&'w [u8]]) -> Option<(usize, &'w [u8])> {
    (0..bytes.len()).find_map(|at| {
        let word = words.iter().find(|word| bytes[at..].starts_with(word))?;
        Some((at, *word))
    })
}

/// Returns the end of the values of an object or of a trailer. A word in a
/// string, in a name or in a comment is not the end.
fn end_of_values(engine: &mut Engine, bytes: &[u8]) -> Run<usize> {
    const ENDS: [&[u8]; 5] = [b"stream", b"endstream", b"endobj", b"trailer", b"startxref"];
    let mut at = 0;
    while let rest @ [first, ..] = &bytes[at..] {
        let size = match token_size(rest) {
            Some(size) => size,
            None => {
                engine.charge(rest.len())?;
                1
            }
        };
        if !matches!(first, b'(' | b'/' | b'%')
            && let Some((end, _)) = find(&rest[..size], &ENDS)
        {
            return Ok(at + end);
        }
        at += size;
    }
    Ok(at)
}

/// Reads the number `7` from the end of the text `7 0 `.
fn object_number(before: &[u8]) -> Option<u32> {
    const LONGEST_HEADER: usize = 40;
    let number = |text: &[u8]| -> Option<(u32, usize)> {
        let text = text.trim_ascii_end();
        let digits = text.iter().rev().take_while(|byte| byte.is_ascii_digit());
        let start = text.len() - digits.count();
        let number = std::str::from_utf8(&text[start..]).ok()?.parse().ok()?;
        Some((number, start))
    };
    let before = &before[before.len().saturating_sub(LONGEST_HEADER)..];
    let (_generation, start) = number(before)?;
    number(&before[..start]).map(|(number, _)| number)
}

fn number_of(value: Option<&Value>) -> Option<f64> {
    match value? {
        Value::Number(number) => Some(*number),
        _ => None,
    }
}

fn default_flate_parameters(value: Option<&Value>) -> bool {
    let parameter = match value {
        Some(Value::List(items)) => match items.as_slice() {
            [one] => Some(one),
            _ => return false,
        },
        other => other,
    };
    match parameter {
        None | Some(Value::Other) => true,
        Some(Value::Dictionary(entries)) => matches!(
            entry(entries, &["Predictor"]),
            None | Some(Value::Other | Value::Number(1.0))
        ),
        _ => false,
    }
}

impl<'a> PdfFile<'a> {
    pub(super) fn open(engine: &mut Engine, bytes: &'a [u8]) -> Run<Option<Self>> {
        let mut file = PdfFile {
            bytes,
            streams: Vec::new(),
            objects: MeteredVec::new(&engine.meter),
            root: 0,
        };
        let mut at = 0;
        while let Some((next, word)) = find(&bytes[at..], &[b"%", b"obj", b"trailer"]) {
            engine.charge(1)?;
            let before = &bytes[..at + next];
            at += next + word.len();
            if word == b"%" {
                let rest = &bytes[at..];
                at += find(rest, &[b"\r", b"\n"]).map_or(rest.len(), |(size, _)| size);
                continue;
            }
            if word == b"trailer" {
                let end = at + end_of_values(engine, &bytes[at..])?;
                file.read_trailer(engine, &bytes[at..end])?;
                at = end;
                continue;
            }
            let Some(number) = object_number(before) else {
                continue;
            };
            let end = at + end_of_values(engine, &bytes[at..])?;
            file.objects.push(Found {
                number,
                stream: None,
                start: at as u32,
                end: end as u32,
            })?;
            at = match bytes[end..].starts_with(b"stream") {
                true => file.read_stream(engine, at, end)?,
                false => end,
            };
        }
        file.objects.sort_by_key(|found| found.number);
        Ok((file.root > 0).then_some(file))
    }

    fn read_stream(&mut self, engine: &mut Engine, start: usize, stream: usize) -> Run<usize> {
        let bytes = self.bytes;
        let mut data = stream + "stream".len();
        data += usize::from(bytes.get(data) == Some(&b'\r'));
        data += usize::from(bytes.get(data) == Some(&b'\n'));
        let after = bytes.get(data..).unwrap_or(&[]);
        let text = lossy_text_of(engine, &bytes[start..stream])?;
        let value = text.as_deref().and_then(first_value);
        let values = value.as_ref().and_then(Value::as_dictionary);
        let get = |name: &str| values.and_then(|values| entry(values, &[name]));
        let size = match number_of(get("Length")).map(|size| size as usize) {
            Some(size) if ends_stream(after.get(size..).unwrap_or(&[])) => size,
            _ => find(after, &[b"endstream"]).map_or(after.len(), |(end, _)| end),
        };
        match get("Type") {
            Some(Value::Name("XRef")) => {
                if let Some(Value::Reference(root)) = get("Root") {
                    self.root = *root;
                }
            }
            Some(Value::Name("ObjStm")) => {
                let filters = match get("Filter") {
                    None | Some(Value::Other) => &[],
                    Some(Value::List(names)) => &names[..],
                    Some(name) => std::slice::from_ref(name),
                };
                let contents = &after[..size];
                let objects = match (filters, get("DecodeParms")) {
                    ([], _) => read_all(engine, contents)?,
                    ([Value::Name("FlateDecode")], parms) if default_flate_parameters(parms) => {
                        read_all(engine, ZlibDecoder::new(contents))?
                    }
                    _ => return Ok(data + size),
                };
                if let [Some(count), Some(first)] = [get("N"), get("First")].map(number_of) {
                    self.add_objects(engine, objects, count as usize, first as usize)?;
                }
            }
            _ => {}
        }
        Ok(data + size)
    }

    fn add_objects(
        &mut self,
        engine: &mut Engine,
        text: MeteredVec<u8>,
        count: usize,
        first: usize,
    ) -> Run<()> {
        let header = text.get(..first).unwrap_or(&[]);
        engine.charge(header.len())?;
        let mut numbers = header
            .split(|b| matches!(b, b'\r' | b'\n'))
            .flat_map(|line| {
                let end = line.iter().position(|b| *b == b'%').unwrap_or(line.len());
                line[..end].split(|b| b.is_ascii_whitespace() || *b == 0)
            })
            .filter(|word| !word.is_empty())
            .map_while(|word| std::str::from_utf8(word).ok()?.parse::<u32>().ok());
        let mut pairs = std::iter::from_fn(|| Some((numbers.next()?, numbers.next()?)))
            .take(count)
            .peekable();
        let stream = Some(self.streams.len() as u32);
        let size = text.len() as u32;
        while let Some((number, start)) = pairs.next() {
            let end = match pairs.peek() {
                Some((_, next)) => next.saturating_add(first as u32),
                None => size,
            };
            let start = start.saturating_add(first as u32);
            self.objects.push(Found {
                number,
                stream,
                start: start.min(size),
                end: end.clamp(start.min(size), size),
            })?;
        }
        self.streams.push(text);
        Ok(())
    }

    fn read_trailer(&mut self, engine: &mut Engine, bytes: &[u8]) -> Run<()> {
        let text = lossy_text_of(engine, bytes)?;
        let value = text.as_deref().and_then(first_value);
        let values = value.as_ref().and_then(Value::as_dictionary);
        if let Some(Value::Reference(root)) = values.and_then(|values| entry(values, &["Root"])) {
            self.root = *root;
        }
        Ok(())
    }

    fn found(&self, number: i32) -> Option<usize> {
        let number = u32::try_from(number).ok()?;
        let end = self.objects.partition_point(|found| found.number <= number);
        let index = end.checked_sub(1)?;
        (self.objects[index].number == number).then_some(index)
    }

    fn read<T>(
        &self,
        engine: &mut Engine,
        index: usize,
        read: impl FnOnce(&mut Engine, &Value) -> Run<Option<T>>,
    ) -> Run<Option<T>> {
        let found = self.objects[index];
        let bytes = match found.stream {
            Some(stream) => &self.streams[stream as usize][..],
            None => self.bytes,
        };
        let text = lossy_text_of(engine, &bytes[found.start as usize..found.end as usize])?;
        match text.as_deref().and_then(first_value) {
            Some(value) => read(engine, &value),
            None => Ok(None),
        }
    }

    fn numbers(&self, engine: &mut Engine, value: &Value) -> Run<Option<Vec<f64>>> {
        let resolve = |engine: &mut Engine, value: &Value| match value {
            Value::Number(number) => Ok(Some(*number)),
            Value::Reference(number) => match self.found(*number) {
                Some(index) => self.read(engine, index, |_, value| Ok(number_of(Some(value)))),
                None => Ok(None),
            },
            _ => Ok(None),
        };
        let all = |engine: &mut Engine, values: &[Value]| {
            let mut numbers = Vec::new();
            for value in values.iter().take(4) {
                let Some(number) = resolve(engine, value)? else {
                    return Ok(None);
                };
                numbers.push(number);
            }
            Ok(Some(numbers))
        };
        match value {
            Value::List(values) => all(engine, values),
            Value::Reference(number) => match self.found(*number) {
                Some(index) => self.read(engine, index, |engine, value| match value {
                    Value::List(values) => all(engine, values),
                    Value::Number(number) => Ok(Some(vec![*number])),
                    _ => Ok(None),
                }),
                None => Ok(None),
            },
            value => Ok(number_of(Some(value)).map(|number| vec![number])),
        }
    }

    fn sides(&self, engine: &mut Engine, value: Option<&Value>) -> Run<Option<[f64; 4]>> {
        let Some(value) = value else { return Ok(None) };
        let numbers = self.numbers(engine, value)?;
        Ok(match numbers.as_deref() {
            Some(&[x0, y0, x1, y1]) => Some([x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)]),
            _ => None,
        })
    }

    pub(super) fn find_page(
        &self,
        engine: &mut Engine,
        wanted: u32,
    ) -> Run<Option<(PageBoxes, u32)>> {
        let catalog = match self.found(self.root) {
            Some(index) => self.read(engine, index, |_, value| {
                let pages = value
                    .as_dictionary()
                    .and_then(|values| entry(values, &["Pages"]));
                Ok(match pages {
                    Some(Value::Reference(number)) => Some(*number),
                    _ => None,
                })
            })?,
            None => None,
        };
        let Some(pages) = catalog else {
            return Ok(None);
        };
        let mut seen = MeteredVec::new(&engine.meter);
        seen.grow_to(self.objects.len(), || false)?;
        let mut waiting = MeteredVec::new(&engine.meter);
        waiting.push((pages, Rc::new(Inherited::default())))?;
        let mut count = 0;
        let mut page = None;
        while let Some((number, above)) = waiting.pop() {
            let Some(index) = self.found(number) else {
                continue;
            };
            if std::mem::replace(&mut seen[index], true) {
                continue;
            }
            self.read(engine, index, |engine, value| {
                let Some(values) = value.as_dictionary() else {
                    return Ok(None);
                };
                let get = |name: &str| entry(values, &[name]);
                let rotation = match get("Rotate") {
                    Some(value) => self.numbers(engine, value)?,
                    None => None,
                };
                let own = Inherited {
                    media: self.sides(engine, get("MediaBox"))?.or(above.media),
                    crop: self.sides(engine, get("CropBox"))?.or(above.crop),
                    rotation: rotation
                        .and_then(|numbers| numbers.first().copied())
                        .or(above.rotation),
                };
                if let Some(kids) = get("Kids") {
                    return self.add_kids(engine, kids, &Rc::new(own), &mut waiting);
                }
                count += 1;
                if count == wanted {
                    page = Some(PageBoxes {
                        // The default of pdfTeX is the paper size `letter`.
                        media: own.media.unwrap_or([0.0, 0.0, 612.0, 792.0]),
                        crop: own.crop,
                        bleed: self.sides(engine, get("BleedBox"))?,
                        trim: self.sides(engine, get("TrimBox"))?,
                        art: self.sides(engine, get("ArtBox"))?,
                        rotation: match own.rotation.unwrap_or(0.0).rem_euclid(360.0) {
                            90.0 => 90,
                            180.0 => 180,
                            270.0 => 270,
                            _ => 0,
                        },
                    });
                }
                Ok(Some(()))
            })?;
        }
        Ok(page.map(|page| (page, count)))
    }

    fn add_kids(
        &self,
        engine: &mut Engine,
        kids: &Value,
        above: &Rc<Inherited>,
        waiting: &mut MeteredVec<(i32, Rc<Inherited>)>,
    ) -> Run<Option<()>> {
        match kids {
            Value::List(kids) => {
                for kid in kids.iter().rev() {
                    if let Value::Reference(number) = kid {
                        waiting.push((*number, above.clone()))?;
                    }
                }
                Ok(Some(()))
            }
            Value::Reference(number) => match self.found(*number) {
                Some(index) => self.read(engine, index, |_, kids| {
                    let Value::List(kids) = kids else {
                        return Ok(None);
                    };
                    for kid in kids.iter().rev() {
                        if let Value::Reference(number) = kid {
                            waiting.push((*number, above.clone()))?;
                        }
                    }
                    Ok(Some(()))
                }),
                None => Ok(None),
            },
            _ => Ok(None),
        }
    }
}

fn ends_stream(after: &[u8]) -> bool {
    const LINE_END: usize = 2;
    let word = b"endstream";
    let after = &after[..after.len().min(LINE_END + word.len())];
    after.trim_ascii_start().starts_with(word)
}

fn lossy_text_of<'b>(
    engine: &mut Engine,
    bytes: &'b [u8],
) -> Run<Option<std::borrow::Cow<'b, str>>> {
    if bytes.len() > MAX_OBJECT_BYTES {
        return Ok(None);
    }
    engine.pay_for_values(bytes.len())?;
    Ok(Some(String::from_utf8_lossy(bytes)))
}

fn read_all(engine: &mut Engine, mut data: impl Read) -> Run<MeteredVec<u8>> {
    let mut out = MeteredVec::new(&engine.meter);
    let mut chunk = [0; 4096];
    while let Ok(size) = data.read(&mut chunk)
        && size > 0
    {
        engine.charge(1 + size / BYTES_PER_STEP)?;
        out.extend_from_slice(&chunk[..size])?;
    }
    Ok(out)
}
