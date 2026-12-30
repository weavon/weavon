//! One disposition for each item of a population.

use crate::{
    D, Error, R, V,
    grammar::{item_id, require, single_line, unique},
    json::{self, Emit, Writer, closed, items},
    wire::{Coverage, CoverageUnit, names},
};
use weavon_base::{Fuel, json::JsonRef};

names! {
    ItemKind {
        PageAtom = "page_atom",
        EditOp = "edit_op",
        DependentNode = "dependent_node",
        TexMeaningToken = "tex_meaning_token",
        ContextClass = "context_class",
    }
    Disposition { Covered = "covered", Residual = "residual" }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry<'a> {
    pub item_id: &'a str,
    pub disposition: Disposition,
    pub owner_or_reason: &'a str,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Ledger<'a> {
    /// The hash of the complete canonical entry array.
    pub digest: D,
    pub page_diff: Option<D>,
    pub item_kind: ItemKind,
    pub total: u64,
    pub explained: u64,
    pub residual: u64,
    /// Whether `entries` holds the complete ledger.
    pub complete: bool,
    pub entries: V<Entry<'a>>,
}

impl<'a> Ledger<'a> {
    pub(crate) fn read(node: JsonRef<'a>, f: &mut Fuel) -> R<Self> {
        let required = [
            "kind",
            "ledger_digest_sha256",
            "item_kind",
            "total_items",
            "explained_items",
            "residual_items",
            "inline_complete",
            "entries",
        ];
        let o = closed(node, &required, &["page_diff_digest_sha256"], f)?;
        Ok(Self {
            digest: o.digest("ledger_digest_sha256")?,
            page_diff: o
                .find("page_diff_digest_sha256")
                .map(json::digest)
                .transpose()?,
            item_kind: ItemKind::read(o.at("item_kind")?)?,
            total: o.count("total_items", f)?,
            explained: o.count("explained_items", f)?,
            residual: o.count("residual_items", f)?,
            complete: o.flag("inline_complete")?,
            entries: entries(o.at("entries")?, f)?,
        })
    }

    pub(crate) fn check(&self, coverage: &Coverage<'_>, f: &mut Fuel) -> R<()> {
        use CoverageUnit as U;
        let units: &[U] = match self.item_kind {
            ItemKind::PageAtom => &[U::Atom],
            ItemKind::EditOp => &[U::Edit],
            ItemKind::DependentNode => &[U::Dependent],
            ItemKind::TexMeaningToken => &[U::Formula, U::Word],
            ItemKind::ContextClass => &[U::ContextClass],
        };
        if !units.contains(&coverage.unit) {
            return Err(Error::Evidence);
        }
        let (covered, residual) = tally(&self.entries, f)?;
        let counts = if self.complete {
            covered == self.explained && residual == self.residual
        } else {
            covered <= self.explained && residual <= self.residual
        };
        if !counts
            || self.explained.checked_add(self.residual) != Some(self.total)
            || (coverage.covered, coverage.total) != (self.explained, self.total)
        {
            return Err(Error::Inventory);
        }
        Ok(())
    }
}

pub(crate) fn entries<'a>(node: JsonRef<'a>, f: &mut Fuel) -> R<V<Entry<'a>>> {
    let mut out = V::new();
    for entry in items(node)? {
        let o = closed(
            entry,
            &["item_id", "disposition", "owner_or_reason"],
            &[],
            f,
        )?;
        out.push(
            Entry {
                item_id: o.text("item_id")?,
                disposition: Disposition::read(o.at("disposition")?)?,
                owner_or_reason: o.text("owner_or_reason")?,
            },
            f,
        )?;
    }
    Ok(out)
}

/// Check each entry and count the covered and residual ones.
pub(crate) fn tally(entries: &[Entry<'_>], f: &mut Fuel) -> R<(u64, u64)> {
    require(
        entries
            .iter()
            .all(|x| item_id(x.item_id) && single_line(x.owner_or_reason)),
    )?;
    unique(entries.iter().map(|x| x.item_id), f)?;
    let covered = entries
        .iter()
        .filter(|x| x.disposition == Disposition::Covered)
        .count();
    Ok((covered as u64, (entries.len() - covered) as u64))
}

impl Emit for Entry<'_> {
    fn emit(&self, w: &mut Writer<'_>) -> R<()> {
        w.object(|w| {
            w.field("disposition", &self.disposition)?;
            w.field("item_id", self.item_id)?;
            w.field("owner_or_reason", self.owner_or_reason)
        })
    }
}
impl Emit for Ledger<'_> {
    fn emit(&self, w: &mut Writer<'_>) -> R<()> {
        w.object(|w| {
            w.field("entries", &*self.entries)?;
            w.field("explained_items", &self.explained)?;
            w.field("inline_complete", &self.complete)?;
            w.field("item_kind", &self.item_kind)?;
            w.field("kind", "exact_cover_ledger")?;
            w.field("ledger_digest_sha256", &self.digest)?;
            w.optional("page_diff_digest_sha256", &self.page_diff)?;
            w.field("residual_items", &self.residual)?;
            w.field("total_items", &self.total)
        })
    }
}
