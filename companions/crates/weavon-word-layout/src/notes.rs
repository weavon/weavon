use super::*;
use crate::{
    story::Block,
    xml::{El, Parts},
};
use alloc::collections::BTreeMap;
use weavon_office_layout_rules::numbers::NumberFormat;

/// A reference to a footnote or an endnote.
pub(crate) struct Note<'a> {
    pub label: String,
    pub blocks: BoundedVec<Block<'a>>,
    pub end: bool,
    /// The section of the reference.
    pub section: usize,
    /// The format and the first number when each page counts its own notes.
    pub by_page: Option<(NumberFormat, i64)>,
}
/// The notes of the document in the order of their references.
pub(crate) struct Notes<'a> {
    bodies: BTreeMap<(bool, i64), El<'a>>,
    /// The `w:sectPr` of each section, and the settings of the document.
    pub sections: Vec<El<'a>>,
    settings: El<'a>,
    section: usize,
    counted: [i64; 2],
    pub items: BoundedVec<Note<'a>>,
    pub separator: El<'a>,
}
impl<'a> Notes<'a> {
    pub fn new(parts: &'a Parts<'a>, sections: Vec<El<'a>>, f: &mut Fuel) -> Result<Self> {
        let mut bodies = BTreeMap::new();
        let mut separator = El::default();
        for (end, kind) in [(false, "footnotes"), (true, "endnotes")] {
            for note in parts.shared(kind).children() {
                f.step(1)?;
                f.reserve(512)?;
                match note.attr("type") {
                    Some("separator") if !end => separator = note,
                    None | Some("normal") => {
                        bodies.insert((end, note.num("id", -1)), note);
                    }
                    _ => {}
                }
            }
        }
        Ok(Self {
            bodies,
            sections,
            settings: parts.shared("settings"),
            section: 0,
            counted: [0; 2],
            items: BoundedVec::new(),
            separator,
        })
    }
    pub fn find(&self, end: bool, id: i64) -> Option<El<'a>> {
        self.bodies.get(&(end, id)).copied()
    }
    /// A setting of `w:footnotePr` or `w:endnotePr` in a section, or else in the document.
    fn setting(&self, end: bool, section: usize, name: &str) -> El<'a> {
        let kind = if end { "endnotePr" } else { "footnotePr" };
        let section = self.sections.get(section).copied().unwrap_or_default();
        let own = section.child(kind).child(name);
        if own.present() {
            own
        } else {
            self.settings.child(kind).child(name)
        }
    }
    pub fn below_text(&self, section: usize) -> bool {
        self.setting(false, section, "pos").val() == Some("beneathText")
    }
    pub fn ends_section(&self) -> bool {
        self.setting(true, 0, "pos").val() == Some("sectEnd")
    }
    pub fn next_section(&mut self) {
        self.section += 1;
        for end in [false, true] {
            if self.setting(end, self.section, "numRestart").val() == Some("eachSect") {
                self.counted[usize::from(end)] = 0;
            }
        }
    }
    /// Counts a reference. A note with a mark of its own has no number.
    pub fn count(&mut self, end: bool, custom: bool, f: &mut Fuel) -> Result<usize> {
        f.reserve(256)?;
        let section = self.section;
        let named = self.setting(end, section, "numFmt").val();
        let format = named.and_then(NumberFormat::from_name).unwrap_or(if end {
            NumberFormat::LowerRoman
        } else {
            NumberFormat::Decimal
        });
        let first = self.setting(end, section, "numStart").num("val", 1);
        let restart = self.setting(end, section, "numRestart").val();
        let mut label = String::new();
        if !custom {
            let counted = &mut self.counted[usize::from(end)];
            label = format.format(first + *counted);
            *counted += 1;
        }
        self.items.push(
            Note {
                label,
                blocks: BoundedVec::new(),
                end,
                section,
                by_page: (!custom && restart == Some("eachPage")).then_some((format, first)),
            },
            f,
        )?;
        Ok(self.items.len() - 1)
    }
}
