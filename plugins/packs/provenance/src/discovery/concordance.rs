//! Concordance load files (`.dat`). Each line is one document, and the first
//! line has the names of the fields.
//!
//! The usual delimiters are the character U+0014 between two fields, `þ`
//! around a field, and `®` for a line break in a field. The reader finds
//! other delimiters, such as `^` and `|`, from the first line.

use std::collections::BTreeMap;

use weavon_core::DecodedText;
use weavon_plugin_kit::doc::{Cell, concat, copy};
use weavon_plugin_kit::text::{lines, parse_number, skip_chars, split_once};
use weavon_plugin_kit::work::{Kept, can_find_name, check_fuel, push};
use weavon_plugin_sdk::{Failure, Output, fueled, has_room, proceed};

use super::bates::{Bates, Break, Range, breaks};
use crate::MAX_ROWS;
use crate::finding::{Findings, UNITS_OF_FINDINGS};
use crate::names::can_compare;
use crate::page::{Page, count};

/// The largest number of fields of a load file.
pub const MAX_FIELDS: usize = 512;

/// The largest number of columns of the table of documents. A load file with
/// more columns gives one list for each document.
const MAX_TABLE_COLUMNS: usize = 8;

/// The characters that give a load file its structure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Delimiters {
    /// The character between two fields.
    pub column: char,
    /// The character before and after each field.
    pub quote: char,
    /// The character that stands for a line break in a field.
    pub newline: char,
}

impl Default for Delimiters {
    fn default() -> Self {
        Delimiters {
            column: '\u{14}',
            quote: 'þ',
            newline: '®',
        }
    }
}

impl Delimiters {
    /// Finds the delimiters of `text` from the first field of its first line.
    /// It gives `None` when the line is not the first line of a load file.
    pub fn detect(text: &str) -> Option<Delimiters> {
        let quote = text.chars().next()?;
        if !matches!(quote, 'þ' | '^') {
            return None;
        }
        let line = lines(text).next()?;
        let rest = line.get(quote.len_utf8()..)?;
        let (name, after) = split_once(rest, quote.encode_utf8(&mut [0; 4]))?;
        let column = after.chars().next().unwrap_or('\u{14}');
        let is_valid = !name.trim().is_empty()
            && column != quote
            && !column.is_alphanumeric()
            && !matches!(column, ' ' | '"' | '\'');
        is_valid.then_some(Delimiters {
            column,
            quote,
            ..Delimiters::default()
        })
    }
}

/// The use of a field. The names of the fields are not a part of the format,
/// so the plugin knows the names that review programs write.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Role {
    /// The first Bates number of the document.
    First,
    /// The last Bates number of the document.
    Last,
    /// The first Bates number of the family of the document.
    FamilyFirst,
    /// The last Bates number of the family of the document.
    FamilyLast,
    /// The number of pages.
    Pages,
    /// The person or the place that had the document.
    Custodian,
    /// The privilege claim.
    Privilege,
}

const ROLES: [(Role, &[&str]); 7] = [
    (
        Role::First,
        &[
            "BEGBATES",
            "BATESBEG",
            "BEGDOC",
            "BEGDOCNO",
            "BEGNO",
            "PRODBEG",
            "PRODBEGDOC",
            "PRODBEGBATES",
            "BATESSTART",
            "STARTBATES",
            "FIRSTBATES",
            "BEGINBATES",
            "BEGINDOC",
            "BEGPROD",
            "BEGCONTROL",
            "BEGINNINGBATES",
        ],
    ),
    (
        Role::Last,
        &[
            "ENDBATES",
            "BATESEND",
            "ENDDOC",
            "ENDDOCNO",
            "ENDNO",
            "PRODEND",
            "PRODENDDOC",
            "PRODENDBATES",
            "BATESSTOP",
            "STOPBATES",
            "LASTBATES",
            "ENDPROD",
            "ENDCONTROL",
            "ENDINGBATES",
        ],
    ),
    (
        Role::FamilyFirst,
        &[
            "BEGATTACH",
            "BEGATT",
            "PRODBEGATTACH",
            "ATTACHBEG",
            "ATTBEG",
            "BEGFAMILY",
            "BEGFAM",
            "BEGATTACHMENT",
            "BATESBEGATTACH",
            "BEGINATTACH",
            "BEGGROUP",
        ],
    ),
    (
        Role::FamilyLast,
        &[
            "ENDATTACH",
            "ENDATT",
            "PRODENDATTACH",
            "ATTACHEND",
            "ATTEND",
            "ENDFAMILY",
            "ENDFAM",
            "ENDATTACHMENT",
            "BATESENDATTACH",
            "ENDGROUP",
        ],
    ),
    (
        Role::Pages,
        &["PAGES", "PGCOUNT", "PAGECOUNT", "PAGECT", "NUMPAGES", "PGS"],
    ),
    (
        Role::Custodian,
        &["CUSTODIAN", "CUST", "CUSTODIANNAME", "PRIMARYCUSTODIAN"],
    ),
    (
        Role::Privilege,
        &[
            "PRIVILEGE",
            "PRIV",
            "PRIVILEGED",
            "PRIVTYPE",
            "PRIVILEGETYPE",
            "PRIVSTATUS",
            "PRIVILEGESTATUS",
            "PRIVDESIGNATION",
            "PRIVILEGEDESIGNATION",
            "PRIVREASON",
            "PRIVILEGEREASON",
            "PRIVILEGEBASIS",
        ],
    ),
];

impl Role {
    /// The role of the field `name`. Case, spaces, and punctuation do not
    /// change the result.
    pub fn of(name: &str) -> Option<Role> {
        /// More letters than the longest name in [`ROLES`] has.
        const LETTERS: usize = 32;
        let letters: String = name
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .map(|c| c.to_ascii_uppercase())
            .take(LETTERS)
            .collect();
        ROLES
            .iter()
            .find(|(_, names)| names.contains(&letters.as_str()))
            .map(|(role, _)| *role)
    }
}

/// A load file. The fields are parts of the text of the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadFile<'t> {
    /// The characters that give the file its structure.
    pub delimiters: Delimiters,
    /// The names of the fields.
    pub fields: Vec<&'t str>,
    /// The values of each document, in the order of `fields`.
    pub documents: Vec<Vec<&'t str>>,
}

struct Records<'t> {
    rest: &'t str,
    delimiters: Delimiters,
}

impl<'t> Records<'t> {
    /// The end of a quoted value is a quote before a column, a line end, or
    /// the end of the file. A different quote is a character of the value.
    fn quoted(&mut self) -> Result<&'t str, Failure> {
        let Delimiters { column, quote, .. } = self.delimiters;
        let text = self.rest;
        for (at, _) in fueled(text.match_indices(quote)) {
            let after = text.get(at + quote.len_utf8()..).unwrap_or_default();
            if after.is_empty() || after.starts_with([column, '\n', '\r']) {
                self.rest = after;
                return Ok(text.get(..at).unwrap_or_default());
            }
        }
        Err(Failure::Malformed)
    }

    fn value(&mut self) -> Result<&'t str, Failure> {
        let Delimiters { column, quote, .. } = self.delimiters;
        if let Some(rest) = self.rest.strip_prefix(quote) {
            self.rest = rest;
            return self.quoted();
        }
        let end = self
            .rest
            .find([column, '\n', '\r'])
            .unwrap_or(self.rest.len());
        let (value, rest) = self.rest.split_at(end);
        self.rest = rest;
        Ok(value)
    }

    fn next(&mut self) -> Result<Option<Vec<&'t str>>, Failure> {
        self.rest = self.rest.trim_start_matches(['\n', '\r', '\u{1A}']);
        if self.rest.is_empty() {
            return Ok(None);
        }
        let mut values = Vec::new();
        loop {
            if values.len() == MAX_FIELDS {
                return Err(Failure::Limit);
            }
            values.push(self.value()?);
            match self.rest.strip_prefix(self.delimiters.column) {
                Some(rest) => self.rest = rest,
                None => return Ok(Some(values)),
            }
        }
    }
}

impl<'t> LoadFile<'t> {
    /// Reads the text of a load file.
    ///
    /// # Errors
    ///
    /// [`Failure::UnknownFormat`] when the first line is not the first line of
    /// a load file, [`Failure::Malformed`] when a field has no end, and
    /// [`Failure::Limit`] for more than [`MAX_FIELDS`] fields or [`MAX_ROWS`]
    /// documents.
    pub fn parse(text: &'t str) -> Result<LoadFile<'t>, Failure> {
        let delimiters = Delimiters::detect(text).ok_or(Failure::UnknownFormat)?;
        let mut records = Records {
            rest: text,
            delimiters,
        };
        let fields = records.next()?.ok_or(Failure::UnknownFormat)?;
        let mut documents = Kept::new(Vec::new());
        while let Some(values) = records.next()? {
            check_fuel(0)?;
            if documents.len() == MAX_ROWS {
                return Err(Failure::Limit);
            }
            push(&mut documents, values)?;
        }
        Ok(LoadFile {
            delimiters,
            fields,
            documents: Kept::into_inner(documents),
        })
    }

    /// The column of each [`Role`], in the order of the roles.
    fn columns(&self) -> [Option<usize>; ROLES.len()] {
        let mut columns = [None; ROLES.len()];
        for (index, name) in self.fields.iter().enumerate() {
            if !can_compare(&[name]) {
                break;
            }
            if let Some(role) = Role::of(name) {
                columns[role as usize].get_or_insert(index);
            }
        }
        columns
    }

    /// Checks the number of values, the Bates numbers, the families, and the
    /// page counts of the documents.
    pub fn check(&self) -> Findings {
        self.report().findings
    }

    fn report(&self) -> Report<'t> {
        let columns = self.columns();
        let mut report = Report::default();
        let mut seen = BTreeMap::new();
        let mut ranges = Vec::new();
        for (index, values) in self.documents.iter().enumerate() {
            let texts = columns.map(|column| {
                let text = column.and_then(|column| values.get(column));
                text.copied().unwrap_or_default()
            });
            if !can_compare(&texts) || !has_room(ranges.try_reserve(1)) {
                break;
            }
            let value = |role: Role| {
                let text = texts[role as usize].trim();
                (!text.is_empty()).then_some(text)
            };
            let first = value(Role::First);
            let name = first.map_or_else(|| format!("Document {}", index + 1), copy);
            let findings = &mut report.findings;
            if values.len() != self.fields.len() {
                findings.error(
                    &name,
                    format!(
                        "The line has {}, and the first line has {}.",
                        count(values.len(), "value", "values"),
                        self.fields.len()
                    ),
                );
            }
            if columns[Role::First as usize].is_some() && first.is_none() {
                findings.error(&name, "The document has no first Bates number.");
            }
            if let Some(first) = first
                && can_find_name(first.len())
                && let Some(before) = seen.insert(first, index + 1)
            {
                findings.error(
                    &name,
                    format!("Document {before} has the same first Bates number."),
                );
            }
            let range = first.and_then(|first| {
                document_range(first, value(Role::Last).unwrap_or(first), &name, findings)
            });
            if let Some(range) = &range {
                check_family(
                    range,
                    value(Role::FamilyFirst),
                    value(Role::FamilyLast),
                    &name,
                    findings,
                );
                if let Some(pages) = value(Role::Pages)
                    && columns[Role::Last as usize].is_some()
                    && parse_number(pages) != Some(range.pages())
                {
                    findings.warning(
                        &name,
                        concat(&[
                            "The page count is ",
                            pages,
                            ", and the Bates range has ",
                            &range.pages().to_string(),
                            ".",
                        ]),
                    );
                }
            }
            let pages = range.as_ref().map_or(0, Range::pages);
            report.pages = report.pages.saturating_add(pages);
            if let Some(custodian) = value(Role::Custodian)
                && can_find_name(custodian.len())
            {
                let total = report.custodians.entry(custodian).or_default();
                total.documents += 1;
                total.pages = total.pages.saturating_add(pages);
            }
            if let Some(privilege) = value(Role::Privilege)
                && can_find_name(privilege.len())
            {
                report.privileges.entry(privilege).or_default().documents += 1;
            }
            ranges.extend(range);
        }
        for found in fueled(breaks(ranges)) {
            match found {
                Break::Overlap(a, b) => report.findings.error(
                    b.first().text(),
                    concat(&[
                        "The range starts in the range of ",
                        &a.first().text(),
                        ", which ends at ",
                        &a.last().text(),
                        ".",
                    ]),
                ),
                Break::Gap(a, b) => report.findings.warning(
                    b.first().text(),
                    concat(&[
                        "No document has the numbers between ",
                        &a.last().text(),
                        " and ",
                        &b.first().text(),
                        ".",
                    ]),
                ),
            }
        }
        report
    }

    /// Writes the load file as UTF-8 with a byte order mark and the line end
    /// CR LF. A line break in a value becomes [`Delimiters::newline`].
    ///
    /// # Errors
    ///
    /// [`Failure::Malformed`] when a value has a delimiter, or when a document
    /// does not have one value for each field.
    pub fn to_bytes(&self) -> Result<Vec<u8>, Failure> {
        let Delimiters {
            column,
            quote,
            newline,
        } = self.delimiters;
        let mut text = String::from('\u{FEFF}');
        for values in std::iter::once(&self.fields).chain(&self.documents) {
            if values.len() != self.fields.len() {
                return Err(Failure::Malformed);
            }
            for (index, value) in values.iter().enumerate() {
                if value.contains([column, quote, newline]) {
                    return Err(Failure::Malformed);
                }
                if index > 0 {
                    text.push(column);
                }
                text.push(quote);
                let value = value.replace("\r\n", "\n");
                text.extend(value.chars().map(|c| match c {
                    '\n' | '\r' => newline,
                    c => c,
                }));
                text.push(quote);
            }
            text.push_str("\r\n");
        }
        Ok(text.into_bytes())
    }
}

#[derive(Default)]
struct Total {
    documents: usize,
    pages: u64,
}

#[derive(Default)]
struct Report<'t> {
    findings: Findings,
    pages: u64,
    custodians: BTreeMap<&'t str, Total>,
    privileges: BTreeMap<&'t str, Total>,
}

fn document_range(first: &str, last: &str, name: &str, findings: &mut Findings) -> Option<Range> {
    let (Some(first), Some(end)) = (Bates::parse(first), Bates::parse(last)) else {
        findings.warning(name, "A Bates number does not end with a number.");
        return None;
    };
    let range = Range::new(first, &end);
    if range.is_none() {
        findings.error(
            name,
            concat(&[
                "The last Bates number ",
                last,
                " does not follow the first.",
            ]),
        );
    }
    range
}

fn check_family(
    range: &Range,
    first: Option<&str>,
    last: Option<&str>,
    name: &str,
    findings: &mut Findings,
) {
    let (Some(first), Some(last)) = (first, last) else {
        return;
    };
    let family = Bates::parse(first)
        .zip(Bates::parse(last))
        .and_then(|(first, last)| Range::new(first, &last));
    if !family.is_some_and(|family| family.contains(range)) {
        findings.error(
            name,
            concat(&[
                "The document is not in its family, ",
                first,
                " to ",
                last,
                ".",
            ]),
        );
    }
}

fn character(c: char) -> Cell {
    match c {
        '\0'..='\u{1F}' => Cell::text(&format!("U+{:04X}", u32::from(c))),
        c => Cell::code(c.encode_utf8(&mut [0; 4])),
    }
}

/// The measured fuel for one byte of a load file with its output. No load file needs
/// less.
const UNITS_PER_BYTE: u64 = 80;
/// The measured fuel to check one document.
const UNITS_PER_DOCUMENT: u64 = 12_000;

pub(crate) fn write(decoded: &DecodedText, output: &mut Output) -> Result<(), Failure> {
    check_fuel(decoded.text.len() as u64 * UNITS_PER_BYTE)?;
    let file = Kept::new(LoadFile::parse(&decoded.text)?);
    let documents = file.documents.len() as u64;
    check_fuel(documents * UNITS_PER_DOCUMENT + UNITS_OF_FINDINGS)?;
    let report = file.report();
    let mut page = Page::start(output, "Concordance load file")?;
    page.facts([
        ("Documents", Cell::text(&file.documents.len().to_string())),
        (
            "Pages",
            match report.pages {
                0 => Cell::default(),
                pages => Cell::text(&pages.to_string()),
            },
        ),
        ("Fields", Cell::text(&file.fields.len().to_string())),
        ("Field separator", character(file.delimiters.column)),
        ("Text qualifier", character(file.delimiters.quote)),
        ("Encoding", Cell::text(decoded.encoding.name())),
    ])?;
    page.findings(&report.findings)?;
    if !report.custodians.is_empty() {
        page.heading(1, "Custodians")?;
        let rows = report.custodians.into_iter().map(|(name, total)| {
            vec![
                value_cell(name, &file.delimiters),
                value_cell(&total.documents.to_string(), &file.delimiters),
                match total.pages {
                    0 => Cell::default(),
                    pages => value_cell(&pages.to_string(), &file.delimiters),
                },
            ]
        });
        page.table(&["Custodian", "Documents", "Pages"], rows)?;
    }
    if !report.privileges.is_empty() {
        page.heading(1, "Privilege")?;
        let rows = report.privileges.into_iter().map(|(name, total)| {
            vec![
                value_cell(name, &file.delimiters),
                value_cell(&total.documents.to_string(), &file.delimiters),
            ]
        });
        page.table(&["Privilege", "Documents"], rows)?;
    }
    if !file.documents.is_empty() {
        page.heading(1, "Documents")?;
        write_documents(&file, &mut page)?;
    }
    page.finish()
}

fn value_cell(value: &str, delimiters: &Delimiters) -> Cell {
    const UNITS_PER_BYTE: u64 = 190;
    if !proceed(value.len() as u64 * UNITS_PER_BYTE) {
        return Cell::default();
    }
    Cell::lines(value.split([delimiters.newline, '\n']))
}

fn write_documents(file: &LoadFile<'_>, page: &mut Page<'_>) -> Result<(), Failure> {
    let width = file.documents.iter().map(Vec::len).max().unwrap_or(0);
    let used: Vec<usize> = (0..width)
        .filter(|&index| {
            let documents = fueled(&file.documents);
            let mut values = documents.filter_map(|values| values.get(index));
            values.any(|value| !skip_chars(value, char::is_whitespace).is_empty())
        })
        .collect();
    let field = |index: usize| file.fields.get(index).copied().unwrap_or("(no name)");
    if used.len() <= MAX_TABLE_COLUMNS {
        let head: Vec<&str> = used.iter().map(|&index| field(index)).collect();
        let rows = file.documents.iter().map(|values| {
            let values = used.iter().map(|&index| values.get(index).copied());
            values
                .map(|value| value_cell(value.unwrap_or_default(), &file.delimiters))
                .collect()
        });
        return page.long_table(&head, file.documents.len(), rows);
    }
    let first = file.columns()[Role::First as usize];
    for (index, values) in file.documents.iter().enumerate() {
        let name = first
            .and_then(|first| values.get(first))
            .map(|name| name.trim())
            .filter(|name| !name.is_empty());
        match name {
            Some(name) => page.heading(2, name)?,
            None => page.heading(2, &format!("Document {}", index + 1))?,
        }
        page.facts(
            values
                .iter()
                .enumerate()
                .map(|(index, value)| (field(index), value_cell(value, &file.delimiters))),
        )?;
    }
    Ok(())
}

pub(super) fn id_cell(text: &str) -> Cell {
    Cell::code(text.trim())
}
