use super::*;
use weavon_ast::SortCold as _;

/// The facts of a citation in the document that the output step needs.
#[derive(Clone, Copy)]
pub(super) struct Place {
    pub(super) location: NoteLocation,
    pub(super) author_in_text: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum NoteLocation {
    Outside,
    Inside,
    Start,
}

impl NoteLocation {
    fn without_start(self) -> Self {
        match self {
            Self::Outside => Self::Outside,
            Self::Inside | Self::Start => Self::Inside,
        }
    }
}

/// The citations of the document in document order: the citations of the
/// metadata first (oracle). A heading with the class
/// `reset-citation-positions` resets the positions at the next citation.
/// A reset inside a top-level div stays in the div. A reset from before
/// the div goes on after it only when the div holds no citation and no
/// reset heading (oracle).
pub(super) fn collect_citations(
    doc: &mut Pandoc,
    terms: &[(String, String)],
) -> (Vec<Citation>, Vec<Place>) {
    let mut out = Vec::new();
    let mut places = Vec::new();
    let mut reset = false;
    // The reset before the open div, and whether a citation or a reset
    // heading of the div used it.
    let mut outside: Option<(bool, bool)> = None;
    visit_citations(doc, &mut |visit| match visit {
        Visit::Reset => {
            reset = true;
            if let Some((_, used)) = &mut outside {
                *used = true;
            }
        }
        Visit::EnterDiv => outside = Some((reset, false)),
        Visit::LeaveDiv => {
            if let Some((before, used)) = outside.take() {
                reset = before && !used;
            }
        }
        Visit::Cite {
            inline: Inline::Cite(b),
            note_location,
        } => {
            let (citations, _) = &**b;
            let mut citation = to_citation(citations, terms);
            citation.reset_position = std::mem::take(&mut reset);
            if let Some((_, used)) = &mut outside {
                *used = true;
            }
            out.push(citation);
            places.push(Place {
                location: note_location,
                author_in_text: citations
                    .first()
                    .is_some_and(|c| c.mode == CitationMode::AuthorInText),
            });
        }
        Visit::Cite { .. } => {}
    });
    (out, places)
}

/// A step of [`visit_citations`].
pub(super) enum Visit<'a> {
    Cite {
        inline: &'a mut Inline,
        note_location: NoteLocation,
    },
    /// A heading with the class `reset-citation-positions` at the top
    /// level or in a top-level div.
    Reset,
    /// The start of a top-level div.
    EnterDiv,
    /// The end of a top-level div.
    LeaveDiv,
}

pub(super) type Visitor<'f> = &'f mut dyn FnMut(Visit<'_>);

/// Visits the citations of the metadata (in the order of the keys, without
/// `nocite`) and then of the blocks, in document order. The walk does not
/// go into a citation. It recurses once for each level of the document,
/// so the depth check comes first.
pub(super) fn visit_citations(doc: &mut Pandoc, f: Visitor) {
    for (key, value) in &mut doc.meta.0 {
        if key.as_str() != "nocite" {
            visit_meta(value, f);
        }
    }
    let visit_top = |block: &mut Block, f: Visitor| {
        if let Block::Header(b) = block
            && b.1.classes.iter().any(|c| c == "reset-citation-positions")
        {
            f(Visit::Reset);
        }
        visit_block(block, NoteLocation::Outside, f);
    };
    for block in &mut doc.blocks {
        match block {
            Block::Div(b) => {
                let (_, children) = &mut **b;
                f(Visit::EnterDiv);
                for child in children {
                    visit_top(child, f);
                }
                f(Visit::LeaveDiv);
            }
            block => visit_top(block, f),
        }
    }
}

fn visit_meta(value: &mut MetaValue, f: Visitor) {
    match value {
        MetaValue::MetaMap(map) => map.values_mut().for_each(|v| visit_meta(v, f)),
        MetaValue::MetaList(list) => list.iter_mut().for_each(|v| visit_meta(v, f)),
        MetaValue::MetaInlines(inlines) => visit_inlines(inlines, NoteLocation::Outside, f),
        MetaValue::MetaBlocks(blocks) => visit_blocks(blocks, NoteLocation::Outside, f),
        MetaValue::MetaBool(_) | MetaValue::MetaString(_) => {}
    }
}

fn visit_blocks(blocks: &mut [Block], note_location: NoteLocation, f: Visitor) {
    for block in blocks {
        visit_block(block, note_location, f);
    }
}

fn visit_rows(rows: &mut [weavon_ast::Row], note_location: NoteLocation, f: Visitor) {
    for row in rows {
        for cell in &mut row.cells {
            visit_blocks(&mut cell.content, note_location, f);
        }
    }
}

fn visit_caption(caption: &mut weavon_ast::Caption, note_location: NoteLocation, f: Visitor) {
    if let Some(short) = &mut caption.short {
        visit_inlines(short, note_location.without_start(), f);
    }
    visit_blocks(&mut caption.long, note_location, f);
}

fn visit_block(block: &mut Block, note_location: NoteLocation, f: Visitor) {
    match block {
        Block::Plain(parts) | Block::Para(parts) => {
            visit_inlines(parts, note_location.without_start(), f);
        }
        Block::Header(b) => {
            let (_, _, parts) = &mut **b;
            visit_inlines(parts, note_location.without_start(), f);
        }
        Block::LineBlock(lines) => {
            for line in lines {
                visit_inlines(line, note_location.without_start(), f);
            }
        }
        Block::BlockQuote(parts) => visit_blocks(parts, note_location, f),
        Block::Div(b) => {
            let (_, parts) = &mut **b;
            visit_blocks(parts, note_location, f)
        }
        Block::BulletList(items) => {
            for item in items {
                visit_blocks(item, note_location, f);
            }
        }
        Block::OrderedList(b) => {
            let (_, items) = &mut **b;
            for item in items {
                visit_blocks(item, note_location, f);
            }
        }
        Block::DefinitionList(items) => {
            for (term, definitions) in items {
                visit_inlines(term, note_location.without_start(), f);
                for definition in definitions {
                    visit_blocks(definition, note_location, f);
                }
            }
        }
        Block::Figure(b) => {
            let (_, caption, parts) = &mut **b;
            visit_caption(caption, note_location, f);
            visit_blocks(parts, note_location, f);
        }
        Block::Table(table) => {
            visit_caption(&mut table.caption, note_location, f);
            visit_rows(&mut table.head.rows, note_location, f);
            for body in &mut table.bodies {
                visit_rows(&mut body.head, note_location, f);
                visit_rows(&mut body.body, note_location, f);
            }
            visit_rows(&mut table.foot.rows, note_location, f);
        }
        Block::CodeBlock(..) | Block::RawBlock(..) | Block::HorizontalRule => {}
    }
}

fn visit_inlines(inlines: &mut [Inline], note_location: NoteLocation, f: Visitor) {
    for (n, inline) in inlines.iter_mut().enumerate() {
        match inline {
            Inline::Cite(..) => f(Visit::Cite {
                inline,
                note_location: if n == 0 {
                    note_location
                } else {
                    note_location.without_start()
                },
            }),
            Inline::Note(blocks) => {
                for (m, block) in blocks.iter_mut().enumerate() {
                    match block {
                        Block::Para(parts) | Block::Plain(parts) if m == 0 => {
                            visit_inlines(parts, NoteLocation::Start, f);
                        }
                        block => visit_block(block, NoteLocation::Inside, f),
                    }
                }
            }
            Inline::Emph(parts)
            | Inline::Underline(parts)
            | Inline::Strong(parts)
            | Inline::Strikeout(parts)
            | Inline::Superscript(parts)
            | Inline::Subscript(parts)
            | Inline::SmallCaps(parts)
            | Inline::Quoted(_, parts) => visit_inlines(parts, note_location.without_start(), f),
            Inline::Link(b) | Inline::Image(b) => {
                let (_, parts, _) = &mut **b;
                visit_inlines(parts, note_location.without_start(), f)
            }
            Inline::Span(b) => {
                let (_, parts) = &mut **b;
                visit_inlines(parts, note_location.without_start(), f)
            }
            Inline::Str(_)
            | Inline::Code(..)
            | Inline::Space
            | Inline::SoftBreak
            | Inline::LineBreak
            | Inline::Math(..)
            | Inline::RawInline(..) => {}
        }
    }
}

/// The citation of one `Cite`.
fn to_citation(citations: &[PandocCitation], terms: &[(String, String)]) -> Citation {
    let mut items = Vec::new();
    for c in citations {
        if c.id.is_empty() || c.id == "*" {
            continue;
        }
        let (locator, mut suffix) = parse_locator(terms, &c.suffix);
        // The suffix of an author-in-text citation that starts with a letter
        // or a digit gets a comma.
        if c.mode == CitationMode::AuthorInText
            && let Some(Inline::Str(text)) = suffix.first()
            && text.chars().next().is_some_and(char::is_alphanumeric)
        {
            suffix.splice(
                0..0,
                [
                    Inline::Str(weavon_core::shared::text_from(",")),
                    Inline::Space,
                ],
            );
        }
        let prefix = (!c.prefix.is_empty()).then(|| {
            let mut prefix = crate::csljson::Inlines(c.prefix.clone());
            prefix.push(Inline::Space);
            prefix.0
        });
        let suffix = (!suffix.is_empty()).then_some(suffix);
        let (label, locator) = match locator {
            Some((label, locator)) => (Some(label), Some(locator)),
            None => (None, None),
        };
        let item = CitationItem {
            id: c.id.to_string(),
            kind: ItemType::NormalCite,
            label,
            locator,
            prefix,
            suffix,
        };
        match c.mode {
            CitationMode::NormalCitation => items.push(item),
            CitationMode::SuppressAuthor => items.push(CitationItem {
                kind: ItemType::SuppressAuthor,
                ..item
            }),
            CitationMode::AuthorInText => {
                items.push(CitationItem {
                    kind: ItemType::AuthorOnly,
                    label: None,
                    locator: None,
                    suffix: None,
                    ..item.clone()
                });
                items.push(CitationItem {
                    kind: ItemType::SuppressAuthor,
                    prefix: None,
                    ..item
                });
            }
        }
    }
    Citation {
        note_number: citations.first().map(|c| c.note_num),
        items,
        ..Citation::default()
    }
}

/// The locator terms of Pandoc's parser: the forms of these terms, in
/// lower case, with the name of each.
pub(super) const LOCATOR_NAMES: [&str; 17] = [
    "book",
    "chapter",
    "column",
    "figure",
    "folio",
    "issue",
    "line",
    "note",
    "opus",
    "page",
    "paragraph",
    "part",
    "section",
    "sub verbo",
    "sub-verbo",
    "verse",
    "volume",
];

pub(super) fn locator_terms(locale: &Locale, names: &[&str]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for &name in names {
        for (_, text) in locale.term_list(name).into_iter().flatten() {
            let text = text.to_lowercase();
            if !text.is_empty() && !out.iter().any(|(t, _)| *t == text) {
                out.push((text, name.to_owned()));
            }
        }
    }
    // The longest term matches first.
    out.sort_cold_by_key(|a| std::cmp::Reverse(a.0.chars().count()));
    out
}

/// A unit of a suffix for the locator parser.
#[derive(Debug, Clone)]
enum Unit<'a> {
    Char(char),
    Space,
    Other(&'a Inline),
}

fn units(inlines: &[Inline]) -> Vec<Unit<'_>> {
    let mut out = Vec::new();
    for inline in inlines {
        match inline {
            Inline::Str(text) => out.extend(text.chars().map(Unit::Char)),
            Inline::Space | Inline::SoftBreak => out.push(Unit::Space),
            other => out.push(Unit::Other(other)),
        }
    }
    out
}

/// The inlines of the units after a locator. Pandoc's parser splits the
/// text at each punctuation character and each space character, and the
/// rest keeps the parts.
fn units_to_inlines(units: &[Unit<'_>]) -> Vec<Inline> {
    let mut out = Vec::new();
    let mut text = weavon_ast::Text::default();
    for unit in units {
        match unit {
            Unit::Char(c)
                if crate::unicode_class::is_punctuation(*c) || crate::haskell::is_space(*c) =>
            {
                if !text.is_empty() {
                    out.push(Inline::Str(std::mem::take(&mut text)));
                }
                out.push(Inline::Str(weavon_core::shared::text_owned(c.to_string())));
            }
            Unit::Char(c) => text.push(*c),
            Unit::Space => {
                if !text.is_empty() {
                    out.push(Inline::Str(std::mem::take(&mut text)));
                }
                out.push(Inline::Space);
            }
            Unit::Other(inline) => {
                if !text.is_empty() {
                    out.push(Inline::Str(std::mem::take(&mut text)));
                }
                out.push((*inline).clone());
            }
        }
    }
    if !text.is_empty() {
        out.push(Inline::Str(text));
    }
    out
}

fn units_text(units: &[Unit<'_>]) -> String {
    units
        .iter()
        .map(|u| match u {
            Unit::Char(c) => c.to_string(),
            Unit::Space => " ".to_owned(),
            Unit::Other(inline) => (stringify(std::slice::from_ref(*inline))).into_string(),
        })
        .collect()
}

fn is_space_unit(unit: Option<&Unit<'_>>) -> bool {
    match unit {
        Some(Unit::Space) => true,
        Some(Unit::Char(c)) => c.is_whitespace(),
        _ => false,
    }
}

/// The position immediately after a page label and its following spaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageLabel {
    /// The index of the first inline to keep.
    pub inline_index: usize,
    /// The number of initial bytes to remove from that inline if it is text.
    pub byte_offset: usize,
}

/// Finds an explicit page label that BibLaTeX will supply itself.
///
/// An absent or invalid language uses English. A valid language without
/// an exact or primary locale has no page labels.
pub fn biblatex_page_label(suffix: &[Inline], lang: Option<&str>) -> Option<PageLabel> {
    let language = lang
        .and_then(|tag| parse_lang(tag).ok())
        .unwrap_or_else(crate::lang::Lang::en_us);
    let locale =
        crate::loader::builtin_locale(&crate::locale::locale_code(&language)).or_else(|| {
            let dialect = crate::locale::primary_dialect(&language)?;
            crate::loader::builtin_locale(&crate::locale::locale_code(&dialect))
        })?;
    let terms = locator_terms(locale, &["page"]);
    let us = units(suffix);
    let mut start = usize::from(matches!(us.first(), Some(Unit::Char(','))));
    while is_space_unit(us.get(start)) {
        start += 1;
    }
    if matches!(us.get(start), Some(Unit::Char('{'))) {
        start += 1;
        while is_space_unit(us.get(start)) {
            start += 1;
        }
    }
    let (_, mut after) = match_label(&terms, &us, start)?;
    while is_space_unit(us.get(after)) {
        after += 1;
    }
    locator_word(&us, after, true)?;

    for (inline_index, inline) in suffix.iter().enumerate() {
        if let Inline::Str(text) = inline {
            if let Some((byte_offset, _)) = text.char_indices().nth(after) {
                return Some(PageLabel {
                    inline_index,
                    byte_offset,
                });
            }
            after -= text.chars().count();
        } else if after == 0 {
            return Some(PageLabel {
                inline_index,
                byte_offset: 0,
            });
        } else {
            after -= 1;
        }
    }
    None
}

/// The locator of a suffix and the rest of the suffix (Pandoc's heuristic,
/// from the manual and from a probe matrix).
pub(super) fn parse_locator(
    terms: &[(String, String)],
    suffix: &[Inline],
) -> (Option<(String, String)>, Vec<Inline>) {
    let us = units(suffix);
    let unchanged = || (None, suffix.to_vec());
    let mut i = 0;
    if matches!(us.first(), Some(Unit::Char(','))) {
        i = 1;
    }
    while is_space_unit(us.get(i)) {
        i += 1;
    }
    if matches!(us.get(i), Some(Unit::Char('{'))) {
        let mut depth = 0usize;
        let mut end = None;
        for (j, unit) in us.iter().enumerate().skip(i) {
            match unit {
                Unit::Char('{') => depth += 1,
                Unit::Char('}') => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(j);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(end) = end else {
            return unchanged();
        };
        let mut content = us.get(i + 1..end).unwrap_or_default();
        while is_space_unit(content.first()) {
            content = content.get(1..).unwrap_or_default();
        }
        let rest = units_to_inlines(us.get(end + 1..).unwrap_or_default());
        if content.is_empty() {
            return (None, rest);
        }
        let text = units_text(content);
        let located = match match_label(terms, content, 0) {
            Some((name, after)) => {
                let locator = units_text(content.get(after..).unwrap_or_default());
                (name, locator.trim_start().to_owned())
            }
            None => (String::new(), text),
        };
        return (Some(located), rest);
    }
    let (label, explicit, start) = match match_label(terms, &us, i) {
        Some((name, mut after)) => {
            while is_space_unit(us.get(after)) {
                after += 1;
            }
            (name, true, after)
        }
        None => ("page".to_owned(), false, i),
    };
    let Some((first, mut end)) = locator_word(&us, start, explicit) else {
        return unchanged();
    };
    let mut locator = first;
    loop {
        let mut j = end;
        let mut separator = String::new();
        if matches!(us.get(j), Some(Unit::Char(','))) {
            separator.push(',');
            j += 1;
        }
        while is_space_unit(us.get(j)) {
            j += 1;
            if !separator.ends_with(' ') {
                separator.push(' ');
            }
        }
        if separator.is_empty() {
            break;
        }
        match locator_word(&us, j, explicit) {
            Some((word, next)) => {
                locator.push_str(&separator);
                locator.push_str(&word);
                end = next;
            }
            None => break,
        }
    }
    (
        Some((label, locator)),
        units_to_inlines(us.get(end..).unwrap_or_default()),
    )
}

/// The longest locator term at `start`, and the place after it. A term
/// that ends with a letter cannot go on with a letter or a digit.
fn match_label(
    terms: &[(String, String)],
    us: &[Unit<'_>],
    start: usize,
) -> Option<(String, usize)> {
    let mut text = String::new();
    let mut ends = Vec::new();
    for (n, unit) in us.iter().enumerate().skip(start) {
        match unit {
            Unit::Char(c) => text.extend(c.to_lowercase()),
            Unit::Space => text.push(' '),
            Unit::Other(..) => break,
        }
        ends.push((text.chars().count(), n + 1));
        if ends.len() > 40 {
            break;
        }
    }
    for (term, name) in terms {
        let length = term.chars().count();
        if !text.chars().take(length).eq(term.chars()) {
            continue;
        }
        let Some(&(_, after)) = ends.iter().find(|(count, _)| *count == length) else {
            continue;
        };
        let ends_with_letter = term.chars().last().is_some_and(char::is_alphanumeric);
        let next_is_letter = matches!(us.get(after), Some(Unit::Char(c)) if c.is_alphanumeric());
        if ends_with_letter && next_is_letter {
            continue;
        }
        return Some((name.clone(), after));
    }
    None
}

fn is_word_char(c: char) -> bool {
    !c.is_whitespace()
        && !matches!(
            c,
            ',' | ';' | '/' | '\u{2014}' | '&' | '"' | '!' | '?' | '{' | '}'
        )
}

/// One word of a locator at `start` and the place after it. A word needs a
/// digit; after an explicit label a roman numeral (or a range of them) also
/// counts. A final period is not part of the word.
fn locator_word(us: &[Unit<'_>], start: usize, roman: bool) -> Option<(String, usize)> {
    let (word, end) = match us.get(start)? {
        Unit::Other(Inline::Math(..)) => return None,
        // Formatted text counts only with a digit.
        Unit::Other(inline) => {
            let text = stringify(std::slice::from_ref(*inline));
            return text
                .chars()
                .any(|c| c.is_ascii_digit())
                .then_some((text.into_string(), start + 1));
        }
        Unit::Char(_) => {
            let mut end = start;
            let mut word = String::new();
            // Parentheses and brackets must pair: an unpaired closing one
            // ends the word, an unpaired opening one rejects it.
            let mut open: Vec<char> = Vec::new();
            while let Some(Unit::Char(c)) = us.get(end) {
                if !is_word_char(*c) {
                    break;
                }
                match c {
                    '(' | '[' => open.push(*c),
                    ')' | ']' => {
                        let pair = if *c == ')' { '(' } else { '[' };
                        if open.last() != Some(&pair) {
                            break;
                        }
                        open.pop();
                    }
                    _ => {}
                }
                word.push(*c);
                end += 1;
            }
            if !open.is_empty() {
                return None;
            }
            while word.ends_with('.') {
                word.pop();
                end -= 1;
            }
            (word, end)
        }
        Unit::Space => return None,
    };
    if word.is_empty() {
        return None;
    }
    let accepted = word.chars().any(|c| c.is_ascii_digit())
        || (roman && word.split(['-', '\u{2013}']).all(is_roman_numeral));
    accepted.then_some((word, end))
}

fn is_roman_numeral(text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    let upper = text.to_ascii_uppercase();
    let mut rest = upper.as_str();
    let mut take = |options: &[&str]| {
        for option in options {
            if let Some(after) = rest.strip_prefix(option) {
                rest = after;
                return;
            }
        }
    };
    for _ in 0..4 {
        take(&["M"]);
    }
    take(&["CM", "CD", "DCCC", "DCC", "DC", "D", "CCC", "CC", "C"]);
    take(&["XC", "XL", "LXXX", "LXX", "LX", "L", "XXX", "XX", "X"]);
    take(&["IX", "IV", "VIII", "VII", "VI", "V", "III", "II", "I"]);
    rest.is_empty()
}
