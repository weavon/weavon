#![forbid(unsafe_code)]

use std::collections::{BTreeMap as Map, BTreeSet as Set};
use std::rc::Rc;
use weavon_base::{
    BudgetError, Fuel,
    hash::{Digest32, Sha256},
    json::JsonError,
};
use weavon_office_io::zip;
use weavon_opc_kernel::{
    self as opc,
    identity::{self, DocumentPin, Origin, StableId},
    opc::{Package, Target},
    xml_ns::{Kind, Node, NodeId, XmlDoc},
};
use weavon_xlsx_calc_core::{CellPos, Value};

mod excel;
mod package;
mod report;
mod resolution;
mod tree;
mod word;
use package::*;
pub use report::*;
pub use resolution::*;
use tree::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Package(opc::Error),
    Budget(BudgetError),
    InvalidOffice,
    InvalidResolution,
    Report(JsonError),
    Conflict(ConflictReason),
    RecordChanged,
}

impl From<opc::Error> for Error {
    fn from(e: opc::Error) -> Self {
        match e {
            opc::Error::Budget(b) => Self::Budget(b),
            _ => Self::Package(e),
        }
    }
}
impl From<BudgetError> for Error {
    fn from(e: BudgetError) -> Self {
        Self::Budget(e)
    }
}
impl From<weavon_base::xml::XmlError> for Error {
    fn from(e: weavon_base::xml::XmlError) -> Self {
        opc::Error::from(e).into()
    }
}
impl From<JsonError> for Error {
    fn from(e: JsonError) -> Self {
        match e {
            JsonError::Budget(err) => Self::Budget(err),
            _ => Self::Report(e),
        }
    }
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Office merge failed ({self:?})")
    }
}
impl std::error::Error for Error {}
pub type Result<T> = std::result::Result<T, Error>;
use ConflictReason::*;
use Error::InvalidOffice as Invalid;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OfficeFormat {
    Docx,
    Xlsx,
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub bytes: usize,
    pub steps: usize,
    pub depth: usize,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            bytes: 2_000_000_000,
            steps: 30_000_000_000u64.min(usize::MAX as u64) as usize,
            depth: 128,
        }
    }
}
impl Limits {
    fn fuel(self) -> Fuel {
        Fuel::new(self.bytes, self.steps, self.depth.min(128))
    }
    fn used(self, f: &Fuel) -> Usage {
        Usage {
            bytes: self.bytes - f.bytes_left(),
            steps: self.steps - f.steps_left(),
        }
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub bytes: usize,
    pub steps: usize,
}

#[derive(Debug, Default)]
pub struct Options {
    pub limits: Limits,
    pub copies: Vec<StaticCopy>,
    pub copy_log_complete: bool,
    pub shifts: Vec<Shift>,
    pub resolutions: Vec<StructuralResolution>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Address {
    pub sheet_id: u32,
    pub cell: CellPos,
}
#[derive(Debug, Clone)]
pub struct StaticCopy {
    pub side: Side,
    pub source: Address,
    pub destination: Address,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Axis {
    Row,
    Column,
}
#[derive(Debug, Clone, Copy)]
pub struct Shift {
    pub side: Side,
    pub sheet_id: u32,
    pub axis: Axis,
    pub first: u32,
    pub count: i32,
}

#[derive(Debug)]
pub struct Merge {
    pub output: Option<Vec<u8>>,
    pub report: MergeReport,
    pub inputs: [Usage; 3],
    pub replays: [Usage; 2],
}

pub fn merge(base: &[u8], ours: &[u8], theirs: &[u8]) -> Result<Merge> {
    merge_with(base, ours, theirs, &Options::default())
}

struct Replay {
    bytes: Vec<u8>,
    pin: DocumentPin,
    facts: excel::Facts,
}
struct Session<'a> {
    bytes: &'a [u8],
    base: &'a Block,
    links: &'a Links,
    tabs: &'a [Vec<Tab>; 3],
    deltas: [Delta; 2],
    evidence: &'a excel::Evidence,
    format: OfficeFormat,
}
impl Session<'_> {
    fn replay(&self, order: [usize; 2], f: &mut Fuel) -> Result<Replay> {
        self.base.charge(f)?;
        let mut root = self.base.clone();
        self.evidence.project(&mut root, self.tabs, order, f)?;
        for pass in order {
            for edit in &self.deltas[pass].edits {
                edit.apply(&mut root, f)?
            }
        }
        root.kids.sort_by(|a, b| a.key.cmp(&b.key));
        for part in &mut root.kids {
            let Some(mut collection) = part.kids.first_mut() else {
                continue;
            };
            let mut old = self.base.by_key(&part.key).and_then(|p| p.kids.first());
            if part.key.as_ref() == BOOK {
                let Some(names) = collection.child_mut("definedNames") else {
                    continue;
                };
                collection = names;
                old = old.and_then(|n| n.child("definedNames"));
            }
            let tag = match collection.tag.as_ref() {
                "comments" => "comment",
                "commentsEx" => "commentEx",
                "footnotes" => "footnote",
                "endnotes" => "endnote",
                "styles" => "style",
                "definedNames" => "definedName",
                _ => continue,
            };
            let ranks: Map<_, _> = old
                .into_iter()
                .flat_map(|n| n.kids.iter().enumerate().map(|(i, k)| (k.key.clone(), i)))
                .collect();
            collection.sort_items(tag, |k| {
                let rank = ranks.get(&k.key);
                (rank.is_none(), rank, k.key.clone())
            });
        }
        let facts = if self.format == OfficeFormat::Xlsx {
            excel::recalculate(&mut root, self.tabs, f)?
        } else {
            excel::Facts::default()
        };
        let changed = self.deltas.iter().any(|d| !d.edits.is_empty());
        let bytes = save(self.bytes, &root, self.links, changed, f)?;
        let pin = DocumentPin::from_bytes(&bytes, f)?;
        Ok(Replay { bytes, pin, facts })
    }
}

fn record_conflict(report: &mut MergeReport, reason: ConflictReason) {
    if matches!(
        reason,
        OrderDivergence | StyleRenameCollision | DeletedTarget | FormulaProvenanceUncertain
    ) {
        let mut groups = Map::<StableIdentity, Vec<usize>>::new();
        for (i, d) in report.dispositions.iter().enumerate() {
            if !matches!(d.disposition, Disposition::Preserved { .. }) {
                groups.entry(d.stable_id.clone()).or_default().push(i);
            }
        }
        for indices in groups.into_values() {
            if indices
                .iter()
                .any(|&i| report.dispositions[i].side == Side::Ours)
                && indices
                    .iter()
                    .any(|&i| report.dispositions[i].side == Side::Theirs)
            {
                report.conflict(reason, &indices);
            }
        }
        if !report.conflicts.is_empty() {
            return;
        }
    }
    let mut indices = vec![];
    for side in [Side::Ours, Side::Theirs] {
        let mut touched: Vec<_> = report
            .dispositions
            .iter()
            .enumerate()
            .filter_map(|(i, d)| {
                (d.side == side && !matches!(d.disposition, Disposition::Preserved { .. }))
                    .then_some(i)
            })
            .collect();
        if touched.is_empty() {
            let path = match report.format {
                OfficeFormat::Docx => WORD,
                OfficeFormat::Xlsx => BOOK,
            };
            let target = StableIdentity::new("package_part", path, Some(path));
            let change = if reason == FormulaProvenanceUncertain {
                "formula"
            } else {
                "move"
            };
            touched.push(report.record(side, target, change, Disposition::Applied));
        }
        indices.extend(touched)
    }
    report.conflict(reason, &indices)
}
fn check_overlap(deltas: &mut [Delta; 2], report: &mut MergeReport) -> Option<ConflictReason> {
    let [ours, theirs] = deltas;
    let left: Map<_, _> = ours
        .edits
        .iter()
        .enumerate()
        .map(|(i, e)| ((&e.trail, e.change), i))
        .collect();
    let deletes = |d: &Delta| {
        d.edits
            .iter()
            .filter(|e| matches!(e.op, Operation::Delete))
            .map(|e| e.trail.clone())
            .collect::<Set<_>>()
    };
    let removed = [deletes(ours), deletes(theirs)];
    let fresh = |e: &Edit| {
        if e.change != "insert" {
            return None;
        }
        let key = e.trail.last()?.split_once(':')?.1;
        if key.contains(":new:") || !key.starts_with("docx_") {
            return None;
        }
        Some((e.target.part_path.clone(), key.to_owned()))
    };
    let new_ids = ours.edits.iter().filter_map(fresh).collect::<Set<_>>();
    for id in theirs.edits.iter().filter_map(fresh) {
        if new_ids.contains(&id) {
            return Some(if id.1.starts_with("docx_style:") {
                StyleRenameCollision
            } else {
                MoveAnchorCollision
            });
        }
    }
    for (side, d) in [&*ours, &*theirs].into_iter().enumerate() {
        for e in &d.edits {
            let end = e.trail.len() - usize::from(e.change == "delete");
            if (1..=end).any(|len| removed[1 - side].contains(&e.trail[..len])) {
                return Some(DeletedTarget);
            }
        }
    }
    for (j, b) in theirs.edits.iter_mut().enumerate() {
        let Some(&i) = left.get(&(&b.trail, b.change)) else {
            continue;
        };
        let a = &ours.edits[i];
        let equal = match (&a.op, &b.op) {
            (Operation::Delete, Operation::Delete) => true,
            (Operation::Skin(a), Operation::Skin(b)) => a == b,
            (Operation::Move(a), Operation::Move(b)) => a == b,
            (Operation::Open(a, _), Operation::Open(b, _))
            | (Operation::Put(a, _), Operation::Put(b, _)) => a.same(b),
            _ => false,
        };
        let k = ours.edits.len() + j;
        if equal && report.dispositions[i].change == report.dispositions[k].change {
            b.op = a.op.clone();
            let first = report.dispositions[i].edit_id.clone();
            let second = report.dispositions[k].edit_id.clone();
            report.dispositions[i].disposition = Disposition::Preserved {
                identical_with: second,
            };
            report.dispositions[k].disposition = Disposition::Preserved {
                identical_with: first,
            };
        } else if a.change == "style_rename"
            || matches!(
                a.target.kind,
                "xlsx_sheet" | "xlsx_defined_name" | "docx_style"
            )
        {
            return Some(StyleRenameCollision);
        } else if a.change == "move" {
            return Some(MoveAnchorCollision);
        }
    }
    None
}
fn named_target(tabs: &[Vec<Tab>; 3], a: &Address) -> Result<StableIdentity> {
    let path = &tabs
        .iter()
        .flatten()
        .find(|t| t.id == a.sheet_id)
        .ok_or(Invalid)?
        .path;
    Ok(StableIdentity::new(
        "xlsx_cell",
        &format!("xlsx_cell:{}", a.cell),
        Some(path),
    ))
}

fn align_renames(base: &Block, branch: &mut Block) {
    let old: Set<_> = base.kids.iter().map(|n| &n.key).collect();
    let new: Set<_> = branch.kids.iter().map(|n| n.key.clone()).collect();
    let missing: Vec<_> = base.kids.iter().filter(|n| !new.contains(&n.key)).collect();
    let added: Vec<_> = branch
        .kids
        .iter_mut()
        .filter(|n| !old.contains(&n.key))
        .collect();
    if let ([a], [b]) = (missing.as_slice(), added.as_slice())
        && a.tag == b.tag
        && (a.tag.as_ref() == "style"
            || a.skin.text == b.skin.text && a.get("localSheetId") == b.get("localSheetId"))
    {
        for n in added {
            n.key = a.key.clone()
        }
    }
}

fn merge_inner(
    bytes: &[u8],
    pkgs: &[Package; 3],
    report: &mut MergeReport,
    options: &Options,
    fuel: &mut [Fuel; 3],
    passes: &mut [Fuel; 2],
) -> Result<Vec<u8>> {
    let mut tabs = [
        tabs(&pkgs[0], &mut fuel[0])?,
        tabs(&pkgs[1], &mut fuel[1])?,
        tabs(&pkgs[2], &mut fuel[2])?,
    ];
    let links = Links::prepare(bytes, pkgs, &tabs, fuel)?;
    for (i, list) in tabs.iter_mut().enumerate() {
        for t in list {
            if let Some(path) = links.aliases[i].get(&t.path) {
                t.path = path.clone()
            }
        }
    }
    let mut trees = snapshots(pkgs, &links, fuel)?;
    let mut problem = links.problem;
    let mut evidence = excel::Evidence::default();
    if report.format == OfficeFormat::Xlsx {
        match excel::prepare(&mut trees, &tabs, options, fuel) {
            Ok(e) => evidence = e,
            Err(Error::Conflict(reason)) => {
                problem.get_or_insert(reason);
            }
            Err(e) => return Err(e),
        }
    }
    let [base, ours, theirs] = &mut trees;
    for changed in [ours, theirs] {
        for path in [BOOK, "word/styles.xml"] {
            if let (Some(a), Some(b)) = (
                base.by_key(path).and_then(|p| p.kids.first()),
                changed.by_key_mut(path).and_then(|p| p.kids.first_mut()),
            ) {
                if path == BOOK {
                    if let (Some(x), Some(y)) =
                        (a.child("definedNames"), b.child_mut("definedNames"))
                    {
                        align_renames(x, y);
                    }
                } else {
                    align_renames(a, b);
                }
            }
        }
    }
    let mut copies = Set::new();
    for (dest, side) in &evidence.conflicts {
        fuel[0].step(1)?;
        fuel[0].reserve(256)?;
        copies.insert((*side, named_target(&tabs, dest)?));
    }
    let mut inferred_insertions = options.copies.is_empty();
    let mut deltas = [Delta::default(), Delta::default()];
    for (i, d) in deltas.iter_mut().enumerate() {
        let side = [Side::Ours, Side::Theirs][i];
        d.diff(&trees[0], &trees[i + 1], &mut vec![], &mut fuel[i + 1])?;
        if d.ambiguous {
            problem.get_or_insert(MoveAnchorCollision);
        }
        for e in &d.edits {
            let change = if !copies.is_empty()
                && e.target.kind == "xlsx_cell"
                && copies.remove(&(side, e.target.clone()))
            {
                inferred_insertions &= e.change == "insert";
                "static_copy"
            } else {
                e.change
            };
            report.record(side, e.target.clone(), change, Disposition::Applied);
        }
    }
    if let Some(reason) = check_overlap(&mut deltas, report) {
        problem.get_or_insert(reason);
    }
    if !evidence.shifts().is_empty() {
        let f = &mut fuel[0];
        let count = report.dispositions.len();
        f.step(count.saturating_mul(1 + count.checked_ilog2().unwrap_or(0) as usize))?;
        f.reserve(count.saturating_mul(192))?;
        let mut recorded = Set::new();
        for d in &report.dispositions {
            if matches!(d.stable_id.kind, "xlsx_row" | "xlsx_column") {
                f.reserve(
                    d.stable_id.id.len() + d.stable_id.part_path.as_ref().map_or(0, String::len),
                )?;
                recorded.insert((d.side, d.change, d.stable_id.clone()));
            }
        }
        let paths: Map<_, _> = tabs[0].iter().map(|t| (t.id, &t.path)).collect();
        for s in evidence.shifts() {
            let path = paths.get(&s.sheet_id).ok_or(Invalid)?;
            f.step(1 + recorded.len().checked_ilog2().unwrap_or(0) as usize)?;
            f.reserve(512 + path.len().saturating_mul(2))?;
            let kind = match s.axis {
                Axis::Row => "xlsx_row",
                Axis::Column => "xlsx_column",
            };
            let key = StableIdentity::new(kind, &format!("{kind}:{}", s.first), Some(path));
            let change = if s.count > 0 { "insert" } else { "delete" };
            if recorded.insert((s.side, change, key.clone())) {
                report.record(s.side, key, change, Disposition::Applied);
            }
        }
    }
    let session = Session {
        bytes,
        base: evidence.original.as_ref().map_or(&trees[0], |t| t),
        evidence: &evidence,
        links: &links,
        tabs: &tabs,
        deltas,
        format: report.format,
    };
    let first = session.replay([0, 1], &mut passes[0]);
    let second = session.replay([1, 0], &mut passes[1]);
    let c = &mut report.commutation_check;
    c.checked_static_copies = evidence.checked;
    c.static_copy_dependencies_clean =
        evidence.conflicts.is_empty() && problem != Some(FormulaProvenanceUncertain);
    for r in [&first, &second] {
        match r {
            Err(Error::Conflict(reason)) => {
                problem.get_or_insert(*reason);
            }
            Err(err) => return Err(*err),
            Ok(_) => {}
        }
    }
    c.ours_then_theirs_digest = first.as_ref().ok().map(|r| r.pin.digest_sha256);
    c.theirs_then_ours_digest = second.as_ref().ok().map(|r| r.pin.digest_sha256);
    c.untouched_parts_byte_equal = first.is_ok() && second.is_ok();
    if let (Ok(a), Ok(b)) = (&first, &second) {
        c.recalculated_formula_count = a.facts.formulas.len();
        if a.bytes != b.bytes {
            problem.get_or_insert(OrderDivergence);
        } else if a.facts.formulas != b.facts.formulas {
            problem.get_or_insert(FormulaProvenanceUncertain);
        }
        let mut dependents = vec![];
        fuel[0].reserve(report.dispositions.len().saturating_mul(64))?;
        let mut cells = Map::new();
        for (index, d) in report.dispositions.iter().enumerate() {
            fuel[0].step(1)?;
            if d.stable_id.kind == "xlsx_cell" {
                cells.entry(&d.stable_id).or_insert(index);
            }
        }
        let mut recalculated = vec![];
        for (address, (expr, value)) in &a.facts.formulas {
            fuel[0].step(1 + cells.len().checked_ilog2().unwrap_or(0) as usize)?;
            fuel[0].reserve(256 + expr.len() + value.len())?;
            let target = named_target(&tabs, address)?;
            let disposition = Disposition::Recalculated {
                formula_expr: expr.clone(),
                recalculated_value: if value.is_empty() {
                    String::from("\"\"")
                } else {
                    value.clone()
                },
            };
            if let Some(&index) = cells.get(&target) {
                if report.dispositions[index].disposition == Disposition::Applied {
                    recalculated.push((index, disposition));
                }
            } else if problem.is_none()
                && evidence.conflicts.is_empty()
                && let Some(side) = evidence.dependents.get(address)
            {
                dependents.push((*side, target, disposition));
            }
        }
        for (index, disposition) in recalculated {
            report.dispositions[index].disposition = disposition;
        }
        for (side, target, disposition) in dependents {
            report.record(side, target, "formula", disposition);
        }
    }
    if !evidence.conflicts.is_empty() {
        inferred_insertions &= copies.is_empty();
        for (side, id) in copies {
            report.record(side, id, "static_copy", Disposition::Applied);
        }
        if problem != Some(OrderDivergence) || !inferred_insertions {
            problem = Some(StaticCopyMutated);
        }
    }
    if let Some(reason) = problem {
        return Err(Error::Conflict(reason));
    }
    let result = first?;
    report.output = Some(result.pin);
    Ok(result.bytes)
}

pub fn merge_with(base: &[u8], ours: &[u8], theirs: &[u8], options: &Options) -> Result<Merge> {
    let limits = options.limits;
    let mut inputs = std::array::from_fn(|_| limits.fuel());
    let mut replays = std::array::from_fn(|_| limits.fuel());
    let [first, second, third] = &mut inputs;
    let packages = [
        Package::open(base, &mut weavon_office_io::session(first))?,
        Package::open(ours, &mut weavon_office_io::session(second))?,
        Package::open(theirs, &mut weavon_office_io::session(third))?,
    ];
    let format = if packages
        .iter()
        .all(|p| p.part(WORD).is_some() && p.part(BOOK).is_none())
    {
        OfficeFormat::Docx
    } else if packages
        .iter()
        .all(|p| p.part(BOOK).is_some() && p.part(WORD).is_none())
    {
        OfficeFormat::Xlsx
    } else {
        return Err(Invalid);
    };
    let mut report = MergeReport {
        format,
        base: DocumentPin::from_bytes(base, &mut inputs[0])?,
        ours: DocumentPin::from_bytes(ours, &mut inputs[1])?,
        theirs: DocumentPin::from_bytes(theirs, &mut inputs[2])?,
        output: None,
        commutation_check: CommutationCheck {
            static_copy_dependencies_clean: true,
            ..Default::default()
        },
        dispositions: vec![],
        conflicts: vec![],
        json: String::new(),
    };
    let output = match merge_inner(
        base,
        &packages,
        &mut report,
        options,
        &mut inputs,
        &mut replays,
    ) {
        Ok(bytes) => Some(bytes),
        Err(Error::Conflict(reason)) => {
            report.commutation_check.static_copy_dependencies_clean =
                !matches!(reason, StaticCopyMutated | FormulaProvenanceUncertain);
            record_conflict(&mut report, reason);
            None
        }
        Err(e) => return Err(e),
    };
    report.encode(&options.resolutions, &mut inputs[0])?;
    Ok(Merge {
        output,
        report,
        inputs: inputs.map(|f| limits.used(&f)),
        replays: replays.map(|f| limits.used(&f)),
    })
}
