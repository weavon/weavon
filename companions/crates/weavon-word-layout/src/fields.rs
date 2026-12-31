use super::*;
use alloc::collections::BTreeMap;
use weavon_office_layout_rules::{
    fields::{
        self, Bookmark, FieldSource, Instruction, Sequences,
        toc::{Candidate, Contents},
    },
    numbers::NumberFormat,
    sections_headers::page_label,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldState {
    Live,
    Cached,
    Stale,
    Unresolved,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldResult {
    pub instruction: Instruction,
    pub cached: String,
    pub value: String,
    pub state: FieldState,
    pub page: u64,
}
pub(crate) struct Heading<'a> {
    pub text: &'a str,
    pub number: &'a str,
    pub style: &'a str,
    pub outline: Option<usize>,
    pub page: u64,
}
/// A page as its fields show it.
#[derive(Clone, Copy)]
pub(crate) struct Numbered {
    pub number: i64,
    pub format: NumberFormat,
}
impl Numbered {
    pub fn label(self) -> String {
        page_label(self.number, self.format)
    }
}
#[derive(Default)]
pub(crate) struct Fields<'a> {
    pub items: BoundedVec<FieldResult>,
    /// The section of each field.
    sections: BoundedVec<usize>,
    pub bookmarks: BoundedVec<(&'a str, u64)>,
    pub headings: BoundedVec<Heading<'a>>,
    pub pages: BoundedVec<Numbered>,
    /// The number of pages of each section.
    pub section_pages: BoundedVec<i64>,
}
struct Values<'a> {
    page: Numbered,
    count: i64,
    section: i64,
    section_pages: i64,
    marks: &'a BTreeMap<&'a str, (u64, String)>,
    at: u64,
}
impl FieldSource for Values<'_> {
    fn page(&self) -> Option<(i64, NumberFormat)> {
        Some((self.page.number, self.page.format))
    }
    fn page_count(&self) -> Option<i64> {
        Some(self.count)
    }
    fn section(&self) -> Option<i64> {
        Some(self.section)
    }
    fn section_page_count(&self) -> Option<i64> {
        Some(self.section_pages)
    }
    fn bookmark(&self, name: &str) -> Option<Bookmark<'_>> {
        let (page, label) = self.marks.get(name)?;
        Some(Bookmark {
            page: label,
            same_page: *page == self.at,
            ..Default::default()
        })
    }
}
/// The fields whose result comes from the layout.
pub(crate) fn is_live(name: &str) -> bool {
    matches!(
        name,
        "PAGE" | "NUMPAGES" | "PAGEREF" | "SECTION" | "SECTIONPAGES"
    )
}
impl Fields<'_> {
    pub fn add(
        &mut self,
        field: &crate::story::Field<'_>,
        page: u64,
        section: usize,
        f: &mut Fuel,
    ) -> Result<usize> {
        f.step(field.cached.len() + 1)?;
        reserve(f, field.cached.len() + 256, 2)?;
        self.items.push(
            FieldResult {
                instruction: field.instruction.clone(),
                cached: field.cached.clone(),
                value: String::new(),
                state: FieldState::Unresolved,
                page,
            },
            f,
        )?;
        self.sections.push(section, f)?;
        Ok(self.items.len() - 1)
    }
    /// Keeps only the first fields.
    pub fn shorten(&mut self, length: usize) {
        while self.items.len() > length {
            self.items.pop();
            self.sections.pop();
        }
    }
    fn contents(&self, instruction: &Instruction, f: &mut Fuel) -> Result<Option<String>> {
        let toc = Contents::new(instruction, ',');
        let mut entries = String::new();
        for item in self.headings.iter() {
            let heading = &Candidate {
                text: item.text,
                style: item.style,
                outline: item.outline,
            };
            reserve(f, item.style.len(), 4)?;
            f.step(item.text.len() + 1)?;
            let Some(level) = toc.level(heading) else {
                continue;
            };
            reserve(f, item.text.len() + item.number.len() + 64, 4)?;
            if !entries.is_empty() {
                entries.push('\n');
            }
            let page = self.pages[item.page as usize - 1].label();
            entries.push_str(&toc.entry(level, item.number, item.text, &page));
        }
        Ok((!entries.is_empty()).then_some(entries))
    }
    pub fn finish(&mut self, recompute: bool, f: &mut Fuel) -> Result<()> {
        let mut marks = BTreeMap::new();
        for &(name, page) in self.bookmarks.iter() {
            f.step(1)?;
            f.reserve(512)?;
            let label = self.pages[page as usize - 1].label();
            marks.entry(name).or_insert((page, label));
        }
        let mut sequences = Sequences::default();
        for at in 0..self.items.len() {
            f.step(1)?;
            let field = &self.items[at];
            f.reserve(field.cached.len() + 1024)?;
            let section = self.sections[at];
            let source = Values {
                page: self.pages[field.page as usize - 1],
                count: self.pages.len() as i64,
                section: section as i64 + 1,
                section_pages: self.section_pages.get(section).copied().unwrap_or(1),
                marks: &marks,
                at: field.page,
            };
            let live = match field.instruction.name.as_str() {
                "TOC" => self.contents(&field.instruction, f)?,
                name if is_live(name) => {
                    fields::evaluate(&field.instruction, &source, &mut sequences)
                }
                _ => None,
            };
            let cached = &field.cached;
            let (state, value) = match live {
                Some(value) if recompute || cached.is_empty() => (FieldState::Live, value),
                Some(value) if value != *cached => (FieldState::Stale, cached.clone()),
                _ if !cached.is_empty() => (FieldState::Cached, cached.clone()),
                _ => (FieldState::Unresolved, String::new()),
            };
            let field = &mut self.items[at];
            (field.state, field.value) = (state, value);
        }
        Ok(())
    }
}
