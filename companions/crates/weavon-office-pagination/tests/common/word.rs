//! Reads the output of `tools/word_blocks.py` and compares the pages of the
//! crate with the pages of Word.
//!
//! A run starts at the start of a document or at a paragraph that Word put at
//! the top of a full page. It ends before a block that the script could not
//! measure. After a line on a different page, the next run starts at the next
//! page of Word.

use weavon_office_pagination::{
    Block, Compat, Document, KeepRules, Line, LineKind, ListId, PageSetup, Paragraph,
    ParagraphSpacing, Section, SectionStart, Space, StoryEnds, StyleId, paginate,
};

const SEPARATOR: f64 = 12.0;

/// Where Word put a line, and the height of the line above its baseline.
#[derive(Clone, Copy)]
struct Place {
    page: usize,
    baseline: f64,
    above: f64,
}

enum Item {
    Unknown,
    Section(Section),
    Paragraph(Paragraph, Vec<Option<Place>>),
}

pub(crate) struct Source {
    line: usize,
    pub(crate) compat: Compat,
    items: Vec<Item>,
}

fn number<T: std::str::FromStr>(field: Option<&&str>) -> Result<T, String> {
    let field = field.ok_or("a field is missing")?;
    field.parse().map_err(|_| format!("bad number {field}"))
}

fn space(field: Option<&&str>) -> Result<Space, String> {
    match field {
        Some(&"auto") => Ok(Space::Auto),
        field => number(field).map(Space::Points),
    }
}

fn read_section(fields: &[&str]) -> Result<Item, String> {
    if fields.get(7) != Some(&"1") {
        return Ok(Item::Unknown);
    }
    let start = match fields.first() {
        Some(&"continuous") => SectionStart::Continuous,
        Some(&"evenPage") => SectionStart::EvenPage,
        Some(&"oddPage") => SectionStart::OddPage,
        _ => SectionStart::NextPage,
    };
    let end = |default| StoryEnds {
        default,
        ..StoryEnds::default()
    };
    Ok(Item::Section(Section {
        start,
        page: PageSetup {
            width: number(fields.get(1))?,
            height: number(fields.get(2))?,
            top: number(fields.get(3))?,
            bottom: number(fields.get(4))?,
            headers: end(number(fields.get(5))?),
            footers: end(number(fields.get(6))?),
        },
        first_number: None,
    }))
}

fn read_paragraph(fields: &[&str]) -> Result<Paragraph, String> {
    let on = |at: usize| fields.get(at) == Some(&"1");
    Ok(Paragraph {
        spacing: ParagraphSpacing {
            before: space(fields.first())?,
            after: space(fields.get(1))?,
            contextual: on(8),
            style: StyleId(number(fields.get(2))?),
            list: number(fields.get(3)).ok().map(ListId),
        },
        keep: KeepRules {
            next: on(4),
            lines: on(5),
            break_before: on(6),
            widow_control: on(7),
        },
        lines: Vec::new(),
    })
}

fn read_line(fields: &[&str]) -> Result<(Line, Option<Place>), String> {
    let above = number(fields.get(1))?;
    let line = Line {
        height: number(fields.get(2))?,
        text: number(fields.get(3))?,
        kind: match fields.first() {
            Some(&"mark") => LineKind::Mark,
            Some(&"break") => LineKind::Break,
            Some(&"text-break") => LineKind::TextThenBreak,
            _ => LineKind::Text,
        },
        ..Line::default()
    };
    let place = number(fields.get(4)).ok().map(|page| -> Result<_, String> {
        Ok(Place {
            page,
            baseline: number(fields.get(5))?,
            above,
        })
    });
    Ok((line, place.transpose()?))
}

pub(crate) fn read(text: &str) -> Result<Vec<Source>, String> {
    let mut sources: Vec<Source> = Vec::new();
    for (index, row) in text.lines().enumerate() {
        let fields: Vec<&str> = row.split('\t').collect();
        let (name, rest) = fields.split_first().ok_or("an empty row")?;
        if *name == "document" {
            let adds = rest.get(1) == Some(&"1");
            sources.push(Source {
                line: index + 1,
                compat: Compat::new(Some(number(rest.first())?), adds),
                items: Vec::new(),
            });
            continue;
        }
        let items = &mut sources.last_mut().ok_or("no document row")?.items;
        match (*name, items.last_mut()) {
            ("section", _) => items.push(read_section(rest)?),
            ("paragraph", _) => items.push(Item::Paragraph(read_paragraph(rest)?, Vec::new())),
            ("line", Some(Item::Paragraph(paragraph, places))) => {
                let (line, place) = read_line(rest)?;
                paragraph.lines.push(line);
                places.push(place);
            }
            _ => items.push(Item::Unknown),
        }
    }
    Ok(sources)
}

/// The result of a comparison.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Score {
    /// The lines on the page where Word put them.
    pub(crate) lines: usize,
    /// The lines of [`Self::lines`] within 0.5 points of the baseline of Word.
    pub(crate) near: usize,
    /// The pages that start with the same line as in Word.
    pub(crate) page_starts: usize,
    /// The pages that start before the line where Word starts them.
    pub(crate) early: usize,
    /// The pages that start after that line.
    pub(crate) late: usize,
}

/// The page of the last line before the item `at`, when Word filled the page.
fn full_page_before(items: &[Item], at: usize) -> Option<usize> {
    match at.checked_sub(1).and_then(|before| items.get(before)) {
        Some(Item::Paragraph(paragraph, places)) => {
            let flows = !matches!(
                paragraph.lines.last()?.kind,
                LineKind::Break | LineKind::TextThenBreak
            );
            places.last()?.filter(|_| flows).map(|place| place.page)
        }
        _ => None,
    }
}

fn first_page(items: &[Item], at: usize) -> Option<usize> {
    match items.get(at) {
        Some(Item::Paragraph(_, places)) => places.first()?.map(|place| place.page),
        _ => None,
    }
}

/// Compares the run that starts at `from`. Returns the item after the run,
/// or the item with the first line on a different page.
fn compare(
    source: &Source,
    (from, section): (usize, Section),
    score: &mut Score,
    report: bool,
    grid: Option<weavon_office_pagination::LayoutGrid>,
) -> usize {
    let items = source.items.get(from..).unwrap_or_default();
    let known = items.iter().map_while(|item| match item {
        Item::Unknown => None,
        Item::Section(section) => Some(Block::Section(*section)),
        Item::Paragraph(paragraph, _) => Some(Block::Paragraph(paragraph.clone())),
    });
    let mut blocks: Vec<Block> = known.collect();
    let end = from + blocks.len();
    if end < source.items.len() {
        while matches!(blocks.last(), Some(Block::Paragraph(last)) if last.keep.next) {
            blocks.pop();
        }
    }
    if let (true, Some(Block::Paragraph(first))) = (from > 1, blocks.first_mut()) {
        first.spacing.before = Space::Points(0.0);
        first.keep.break_before = false;
    }
    let document = Document {
        compat: source.compat,
        section,
        note_separator: SEPARATOR,
        blocks,
        max_pages: 10_000,
    };
    let result = match grid {
        Some(grid) => weavon_office_pagination::paginate_on_grid(&document, grid),
        None => paginate(&document),
    };
    let Ok(pages) = result else {
        return end;
    };
    let mut offset = None;
    let mut last_page = None;
    let mut drift = 0.0;
    for (index, page) in pages.iter().enumerate() {
        for fragment in &page.fragments {
            let Some(Item::Paragraph(paragraph, places)) = items.get(fragment.block) else {
                continue;
            };
            let mut top = fragment.top;
            for at in fragment.lines.clone() {
                let (Some(line), Some(place)) = (paragraph.lines.get(at), places.get(at)) else {
                    continue;
                };
                if let Some(place) = place {
                    let word = place.page - *offset.get_or_insert(place.page);
                    if word != index {
                        if word > index {
                            score.late += 1;
                        } else {
                            score.early += 1;
                        }
                        if report {
                            println!(
                                "row {}: item {} line {at} is on page {} in Word, not {}",
                                source.line,
                                from + fragment.block,
                                place.page + 1,
                                place.page + 1 + index - word,
                            );
                        }
                        return from + fragment.block;
                    }
                    score.lines += 1;
                    if last_page.replace(word).is_some_and(|last| last != word) {
                        score.page_starts += 1;
                        drift = 0.0;
                    }
                    let error = top + place.above - place.baseline;
                    if error.abs() < 0.5 {
                        score.near += 1;
                    }
                    if report && (error - drift).abs() > 0.5 {
                        println!(
                            "row {}: item {} line {at} is {:+.2} points lower than in Word",
                            source.line,
                            from + fragment.block,
                            error - drift,
                        );
                    }
                    drift = error;
                }
                top += line.height;
            }
        }
    }
    end
}

pub(crate) fn run(sources: &[Source], report: bool) -> Score {
    run_grid(sources, report, None)
}

pub(crate) fn run_grid(
    sources: &[Source],
    report: bool,
    grid: Option<weavon_office_pagination::LayoutGrid>,
) -> Score {
    let mut score = Score::default();
    for source in sources {
        let mut section = None;
        let mut at = 0;
        let mut next = 0;
        while let Some(item) = source.items.get(at) {
            match item {
                Item::Section(new) => section = Some(*new),
                Item::Unknown if at == 0 => section = None,
                Item::Unknown => {}
                Item::Paragraph(..) if at >= next => {
                    let page = first_page(&source.items, at);
                    let starts_page = full_page_before(&source.items, at)
                        .zip(page)
                        .is_some_and(|(before, page)| before < page);
                    if let Some(section) = section.filter(|_| at == 1 || starts_page) {
                        next = compare(source, (at, section), &mut score, report, grid).max(at + 1);
                    }
                }
                Item::Paragraph(..) => {}
            }
            at += 1;
        }
    }
    score
}
