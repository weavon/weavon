mod annotations;
mod compare;
mod content;
mod font;
mod form;
mod geometry;
mod ink;
mod metadata;
mod overlay;
mod paint;
mod path;
mod slots;
mod structure;
mod text;
mod thin;

use std::collections::{HashMap, HashSet};

use weavon_core::{SortCold as _, SortColdFn as _};
use weavon_cos::{CosDoc, Dict, Indirect, ObjRef, Object, Page, Rect};

use self::overlay::Overlay;
use self::thin::PlacedLine;
use crate::budget::{Budget, Step};
use crate::check::CheckLimits;
use crate::error::Result;
use crate::form::{Field, Rules, catalog, fields};
use crate::report::{Change, ChangeKind, Finding, FindingKind, Permission};

const ETSI_EXTENSION: &[u8] = b"ESIC";

pub(crate) struct Diff<'a> {
    file: &'a [u8],
    before: &'a CosDoc<'a>,
    after: &'a CosDoc<'a>,
    rules: Rules,
    limits: &'a CheckLimits,
    /// The objects of the signed file that have a comparison of their own.
    compared_apart: HashSet<ObjRef>,
    equal: HashSet<(ObjRef, ObjRef)>,
    budget: Budget,
    /// The update turns `/NeedAppearances` on or off, so a reader can show a
    /// different text for each field.
    redraws_fields: bool,
    overlays: Vec<Overlay>,
    thin_lines: Vec<PlacedLine>,
    findings: Vec<Finding>,
    changes: Vec<Change>,
}

pub(crate) fn diff(
    file: &[u8],
    before: &CosDoc<'_>,
    after: &CosDoc<'_>,
    rules: Rules,
    limits: &CheckLimits,
) -> Result<(Vec<Finding>, Vec<Change>)> {
    let mut diff = Diff {
        file,
        before,
        after,
        rules,
        limits,
        compared_apart: HashSet::new(),
        equal: HashSet::new(),
        budget: Budget::new(limits.max_values),
        redraws_fields: false,
        overlays: Vec::new(),
        thin_lines: Vec::new(),
        findings: Vec::new(),
        changes: Vec::new(),
    };
    let compared = diff.document();
    let compared = diff.budget.unless_damaged(compared);
    if diff.budget.explain(compared)?.is_none() {
        diff.finding(FindingKind::Unreadable, None, None);
    }
    diff.permissions();
    Ok((sorted(diff.findings), sorted(diff.changes)))
}

fn sorted<T: Ord>(mut items: Vec<T>) -> Vec<T> {
    items.sort_cold();
    items.dedup();
    items
}

#[derive(Clone, Copy)]
struct Source<'d, 's> {
    doc: &'d CosDoc<'s>,
    signed: &'d CosDoc<'s>,
}

impl Source<'_, '_> {
    fn is_signed(&self, object: &Object) -> bool {
        object.as_reference().is_some_and(|r| {
            let signed = self.signed.xref_entry(r.num);
            signed.is_some() && signed == self.doc.xref_entry(r.num)
        })
    }
}

impl<'a> Diff<'a> {
    fn signed(&self) -> Source<'a, 'a> {
        Source {
            doc: self.before,
            signed: self.before,
        }
    }

    fn updated(&self) -> Source<'a, 'a> {
        Source {
            doc: self.after,
            signed: self.before,
        }
    }
}

impl Diff<'_> {
    fn finding(&mut self, kind: FindingKind, object: Option<ObjRef>, page: Option<usize>) {
        let page = page.map(|index| index + 1);
        self.findings.push(Finding { kind, object, page });
    }

    fn change(&mut self, kind: ChangeKind, object: Option<ObjRef>, page: Option<usize>) {
        let page = page.map(|index| index + 1);
        self.changes.push(Change { kind, object, page });
    }

    fn document(&mut self) -> Step<()> {
        let before = self.budget.keep(self.before.pages())?;
        let after = self.budget.keep(self.after.pages())?;
        let fields_before = fields(self.before, &mut self.budget)?;
        let fields_after = fields(self.after, &mut self.budget)?;
        let catalog = catalog(self.before, &mut self.budget)?;
        self.compared_apart.extend(self.before.root());
        self.compared_apart.extend(catalog.get_ref(b"AcroForm"));
        self.compared_apart
            .extend(catalog.get_ref(b"StructTreeRoot"));
        self.compared_apart.extend(before.iter().map(|page| page.r));
        self.compared_apart
            .extend(fields_before.iter().map(|field| field.r));
        for page in &before {
            for annotation in self.budget.array(self.before, page.get(b"Annots"))? {
                let dict = self.budget.dict(self.before, Some(&annotation))?;
                let is_window = dict.is_some_and(|dict| is_window(&dict));
                self.compared_apart
                    .extend(annotation.as_reference().filter(|_| !is_window));
            }
        }
        let old_fields = FieldList::new(&fields_before);
        let new_fields = FieldList::new(&fields_after);
        self.catalog()?;
        self.page_list(&before, &after);
        let places = last_places(&mut after.iter().map(|page| Some(page.r)));
        for (index, page) in before.iter().enumerate() {
            if let Some(&at) = places.get(&page.r) {
                self.page(index, page, &after[at])?;
                self.annotations(index, page, &after[at], &old_fields, &new_fields)?;
            }
        }
        self.form(&before, &old_fields, &new_fields)?;
        self.structure_tree()?;
        self.covered_content(&before)
    }

    fn catalog(&mut self) -> Step<()> {
        if self.before.root() != self.after.root() {
            self.finding(FindingKind::CatalogReplaced, self.after.root(), None);
        }
        let info = |doc: &CosDoc<'_>| doc.trailer().get(b"Info").cloned();
        if !self.same(info(self.before).as_ref(), info(self.after).as_ref())? {
            self.change(ChangeKind::Metadata, self.after.info(), None);
        }
        let before = catalog(self.before, &mut self.budget)?;
        let after = catalog(self.after, &mut self.budget)?;
        for key in self.changed_keys(&before, &after, &[b"AcroForm", b"StructTreeRoot"])? {
            let object = after.get_ref(key);
            match key {
                b"DSS" => self.change(ChangeKind::ValidationData, object, None),
                b"Extensions" | b"Version" => {
                    let kind = self.version_change(key, &before, &after)?;
                    self.change(kind, object, None);
                }
                b"Metadata" => {
                    if self.is_valid_metadata(after.get(b"Metadata"))? {
                        self.change(ChangeKind::Metadata, object, None);
                    } else {
                        self.finding(FindingKind::CatalogEntry, object, None);
                    }
                }
                b"Pages" => self.finding(FindingKind::PageTree, object, None),
                b"OCProperties" => self.finding(FindingKind::Layers, object, None),
                _ => self.finding(FindingKind::CatalogEntry, object, None),
            }
        }
        Ok(())
    }

    /// A tool that adds validation data or a time stamp also names the
    /// extension of ETSI EN 319 142-1 that permits them.
    fn version_change(&mut self, key: &[u8], before: &Dict, after: &Dict) -> Step<ChangeKind> {
        let old = self.budget.entries(self.before, before.get(key))?;
        let new = self.budget.entries(self.after, after.get(key))?;
        let names_etsi = new.get(ETSI_EXTENSION).is_some();
        let is_same = self.changed_keys(&old, &new, &[ETSI_EXTENSION])?.is_empty();
        Ok(match names_etsi && is_same {
            true => ChangeKind::ValidationData,
            false => ChangeKind::Version,
        })
    }

    fn page_list(&mut self, before: &[Page], after: &[Page]) {
        let refs = |pages: &[Page]| -> Vec<ObjRef> { pages.iter().map(|page| page.r).collect() };
        let (old, new) = (refs(before), refs(after));
        if old == new {
            return;
        }
        let gone = |list: &[ObjRef], other: &[ObjRef]| -> Vec<(usize, ObjRef)> {
            let other = last_places(&mut other.iter().map(|&r| Some(r)));
            let missing = |(_, r): &(usize, ObjRef)| !other.contains_key(r);
            list.iter().copied().enumerate().filter(missing).collect()
        };
        let (removed, added) = (gone(&old, &new), gone(&new, &old));
        for &(index, r) in &removed {
            self.finding(FindingKind::PageRemoved, Some(r), Some(index));
        }
        for &(index, r) in &added {
            self.finding(FindingKind::PageAdded, Some(r), Some(index));
        }
        if removed.is_empty() && added.is_empty() {
            self.finding(FindingKind::PageRemoved, None, None);
        }
    }

    fn page(&mut self, index: usize, before: &Page, after: &Page) -> Step<()> {
        let ignored: [&[u8]; 2] = [b"Annots", b"Parent"];
        let (old, new) = (before.materialized(), after.materialized());
        for key in self.changed_keys(&old, &new, &ignored)? {
            let kind = match key {
                b"Contents" => FindingKind::PageContent,
                b"MediaBox" | b"CropBox" | b"BleedBox" | b"TrimBox" | b"ArtBox" | b"Rotate"
                | b"UserUnit" => FindingKind::PageBox,
                b"Resources" => FindingKind::PageResources,
                b"Metadata" => {
                    if self.is_valid_metadata(new.get(b"Metadata"))? {
                        self.change(ChangeKind::Metadata, Some(after.r), Some(index));
                    } else {
                        self.finding(FindingKind::PageEntry, Some(after.r), Some(index));
                    }
                    continue;
                }
                b"LastModified" | b"PieceInfo" => {
                    self.change(ChangeKind::Metadata, Some(after.r), Some(index));
                    continue;
                }
                // The order in which the tab key goes to the annotations.
                b"Tabs" => continue,
                _ => FindingKind::PageEntry,
            };
            self.finding(kind, Some(after.r), Some(index));
        }
        Ok(())
    }

    fn is_valid_metadata(&mut self, value: Option<&Object>) -> Step<bool> {
        let Some(value) = value else {
            return Ok(false);
        };
        let Indirect::Stream(stream) = self.budget.resolve(self.after, value)? else {
            return Ok(false);
        };
        if !stream.dict.has_name(b"Type", b"Metadata") || !stream.dict.has_name(b"Subtype", b"XML")
        {
            return Ok(false);
        }
        let decoded = self.budget.keep(self.after.decode_stream(&stream));
        let Some(bytes) = self.budget.unless_damaged(decoded)? else {
            return Ok(false);
        };
        self.budget.take(bytes.len())?;
        Ok(metadata::is_valid_xmp(&bytes))
    }

    fn rect(&mut self, doc: &CosDoc<'_>, annotation: &Dict) -> Step<Option<Rect>> {
        let numbers = self.budget.numbers(doc, annotation.get(b"Rect"))?;
        Ok(match numbers[..] {
            [x0, y0, x1, y1] => Rect::new(x0, y0, x1, y1),
            _ => None,
        })
    }

    fn permissions(&mut self) {
        let permission = self.rules.permission.unwrap_or(Permission::Annotate);
        let (permitted, refused): (Vec<Change>, Vec<Change>) = std::mem::take(&mut self.changes)
            .into_iter()
            .partition(|change| change.kind.needs() <= permission);
        self.changes = permitted;
        self.findings
            .extend(refused.into_iter().map(|change| Finding {
                kind: FindingKind::NotPermitted(change.kind),
                object: change.object,
                page: change.page,
            }));
    }
}

fn is_window(annotation: &Dict) -> bool {
    annotation.has_name(b"Subtype", b"Popup")
}

fn last_places(references: &mut dyn Iterator<Item = Option<ObjRef>>) -> HashMap<ObjRef, usize> {
    let mut places = HashMap::new();
    for (at, r) in references.enumerate() {
        if let Some(r) = r {
            places.insert(r, at);
        }
    }
    places
}

struct FieldList<'f>(Vec<&'f Field>);

impl<'f> FieldList<'f> {
    fn new(fields: &'f [Field]) -> Self {
        let mut fields: Vec<&Field> = fields.iter().collect();
        fields.sort_cold_fn(|a, b| a.r.cmp(&b.r));
        FieldList(fields)
    }

    fn get(&self, r: ObjRef) -> Option<&'f Field> {
        let at = self.0.binary_search_by_key(&r, |field| field.r).ok()?;
        Some(self.0[at])
    }

    fn has(&self, r: ObjRef) -> bool {
        self.get(r).is_some()
    }
}
