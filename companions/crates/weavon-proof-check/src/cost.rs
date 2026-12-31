//! Layout optima and impossible page budgets.

use crate::{
    Buf, D, Error, R, V,
    arithmetic::{BigRational, Fraction},
    coverage::{Pins, count_population, load_pins},
    grammar::{item_id, require, rounds, unique},
    json::{self, Emit, Fields, Writer, canonical, closed, count, fraction, sha256},
    request::Request,
    wire::{Certificate, Evidence, nonempty},
};
use core::cmp::Ordering;
use weavon_base::{Fuel, json::JsonRef};

/// One complete path through the prefix table, the span and the suffix table.
#[derive(Debug, PartialEq, Eq)]
pub struct Candidate<'a> {
    pub state_in: &'a str,
    pub state_out: &'a str,
    pub prefix: Fraction,
    pub span: Fraction,
    pub suffix: Fraction,
    pub total: Fraction,
    pub breaks: V<u64>,
}

/// A chosen layout and the complete set of candidates that it beats.
#[derive(Debug, PartialEq, Eq)]
pub struct Join<'a> {
    pub table: D,
    pub prefix_cut: u64,
    pub suffix_cut: u64,
    pub chosen: Candidate<'a>,
    pub candidates: V<Candidate<'a>>,
    /// A lower bound on each layout outside the candidate window.
    pub least_outside: Option<Fraction>,
}

/// A budget that is smaller than the height of each variant.
#[derive(Debug, PartialEq, Eq)]
pub struct TooFull<'a> {
    pub table: D,
    pub budget: Fraction,
    pub required: Fraction,
    pub cases: V<(&'a str, Fraction)>,
}

fn nonnegative(x: Fraction, f: &mut Fuel) -> R<BigRational> {
    let x = BigRational::from_wire(x, f)?;
    if x.signum() < 0 {
        return Err(Error::Range);
    }
    Ok(x)
}

impl<'a> Candidate<'a> {
    fn read(o: Fields<'a>, names: [&str; 7], f: &mut Fuel) -> R<Self> {
        let [state_in, state_out, prefix, span, suffix, total, breaks] = names;
        let mut ends = V::new();
        for x in nonempty(o.at(breaks)?)? {
            ends.push(count(x, f)?, f)?;
        }
        Ok(Self {
            state_in: o.text(state_in)?,
            state_out: o.text(state_out)?,
            prefix: fraction(o.at(prefix)?, f)?,
            span: fraction(o.at(span)?, f)?,
            suffix: fraction(o.at(suffix)?, f)?,
            total: fraction(o.at(total)?, f)?,
            breaks: ends,
        })
    }
    fn check(&self, f: &mut Fuel) -> R<BigRational> {
        require(item_id(self.state_in) && item_id(self.state_out))?;
        f.step(self.breaks.len())?;
        if self.breaks.first().is_none_or(|&at| at == 0)
            || self.breaks.windows(2).any(|pair| pair[0] >= pair[1])
        {
            return Err(Error::Range);
        }
        let head = nonnegative(self.prefix, f)?.add(&nonnegative(self.span, f)?, f)?;
        let sum = head.add(&nonnegative(self.suffix, f)?, f)?;
        if sum != BigRational::from_wire(self.total, f)? {
            return Err(Error::Mismatch);
        }
        Ok(sum)
    }
}

impl<'a> Join<'a> {
    pub(crate) fn read(node: JsonRef<'a>, f: &mut Fuel) -> R<Self> {
        let required = [
            "kind",
            "mode",
            "table_digest_sha256",
            "prefix_cut",
            "suffix_cut",
            "chosen_state_in",
            "chosen_state_out",
            "chosen_prefix_cost",
            "chosen_span_cost",
            "chosen_suffix_cost",
            "chosen_total_cost",
            "chosen_breaks",
            "candidates",
        ];
        let o = closed(node, &required, &["least_outside_window"], f)?;
        let names = [
            "state_in",
            "state_out",
            "prefix_cost",
            "span_cost",
            "suffix_cost",
            "total_cost",
            "breaks",
        ];
        let mut candidates = V::new();
        for x in o.items("candidates")? {
            candidates.push(Candidate::read(closed(x, &names, &[], f)?, names, f)?, f)?;
        }
        let chosen = [
            "chosen_state_in",
            "chosen_state_out",
            "chosen_prefix_cost",
            "chosen_span_cost",
            "chosen_suffix_cost",
            "chosen_total_cost",
            "chosen_breaks",
        ];
        Ok(Self {
            table: o.digest("table_digest_sha256")?,
            prefix_cut: o.count("prefix_cut", f)?,
            suffix_cut: o.count("suffix_cut", f)?,
            chosen: Candidate::read(o, chosen, f)?,
            candidates,
            least_outside: match o.find("least_outside_window") {
                Some(node) => Some(fraction(node, f)?),
                None => None,
            },
        })
    }

    pub(crate) fn check(&self, f: &mut Fuel) -> R<()> {
        if self.prefix_cut > self.suffix_cut {
            return Err(Error::Range);
        }
        let best = self.chosen.check(f)?;
        let mut found = false;
        for x in self.candidates.iter() {
            f.step(x.breaks.len().min(self.chosen.breaks.len()) + 1)?;
            let order = x.check(f)?.cmp(&best, f)?;
            if order.then_with(|| x.breaks[..].cmp(&self.chosen.breaks)) == Ordering::Less {
                return Err(Error::Mismatch);
            }
            found |= *x == self.chosen;
        }
        if !found {
            return Err(Error::Unbound);
        }
        if let Some(bound) = self.least_outside
            && best.cmp(&nonnegative(bound, f)?, f)? == Ordering::Greater
        {
            return Err(Error::Mismatch);
        }
        Ok(())
    }
}

impl<'a> TooFull<'a> {
    pub(crate) fn read(node: JsonRef<'a>, f: &mut Fuel) -> R<Self> {
        let required = [
            "kind",
            "mode",
            "table_digest_sha256",
            "available_budget",
            "minimum_required_bound",
            "domain_cases",
        ];
        let o = closed(node, &required, &[], f)?;
        let mut cases = V::new();
        for case in o.items("domain_cases")? {
            let o = closed(case, &["variant_id", "min_height"], &[], f)?;
            cases.push(
                (o.text("variant_id")?, fraction(o.at("min_height")?, f)?),
                f,
            )?;
        }
        Ok(Self {
            table: o.digest("table_digest_sha256")?,
            budget: fraction(o.at("available_budget")?, f)?,
            required: fraction(o.at("minimum_required_bound")?, f)?,
            cases,
        })
    }

    pub(crate) fn check(&self, f: &mut Fuel) -> R<()> {
        require(self.cases.iter().all(|x| item_id(x.0)))?;
        unique(self.cases.iter().map(|x| x.0), f)?;
        let budget = BigRational::from_wire(self.budget, f)?;
        let required = BigRational::from_wire(self.required, f)?;
        if budget.signum() <= 0 || required.cmp(&budget, f)? != Ordering::Greater {
            return Err(Error::Mismatch);
        }
        let mut attained = false;
        for &(_, height) in self.cases.iter() {
            match BigRational::from_wire(height, f)?.cmp(&required, f)? {
                Ordering::Less => return Err(Error::Mismatch),
                Ordering::Equal => attained = true,
                Ordering::Greater => {}
            }
        }
        if !attained {
            return Err(Error::Mismatch);
        }
        Ok(())
    }
}

/// Which pin of a layout the certificate must justify.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutPin {
    Optimum,
    Infeasibility,
}

/// Replay a certificate against the RFC 13 layout that pins it.
///
/// The host measures the cost table again to answer [`crate::coverage::request`].
/// That table is the evidence object without `kind`, `mode`, its digest and the
/// chosen or least value. A candidate that the certificate leaves out is therefore
/// a mismatch.
/// This does not validate the page frames of the layout.
pub fn verify_layout(
    layout: &[u8],
    certificate: &[u8],
    pin: LayoutPin,
    pins: &mut dyn Pins,
    f: &mut Fuel,
) -> R<()> {
    let doc = json::parse(layout, f)?;
    let required = [
        "schema",
        "schema_version",
        "layout_id",
        "producer",
        "engine_version",
        "policy_id",
        "profile",
        "chooser_kind",
        "freshness",
        "revision_id",
        "generation",
        "source_digest_sha256",
        "frame_digest_sha256",
        "timing",
        "page_count",
        "pages",
    ];
    let optional = [
        "book_state",
        "word_replay_config",
        "fit_contract",
        "optimum_certificate_digest_sha256",
    ];
    let layout = closed(doc.root(), &required, &optional, f)?;
    layout.tag("schema", "weavon.layout")?;
    layout.tag("schema_version", "1.0")?;
    let pages = layout.count("page_count", f)?;
    let fit = match layout.find("fit_contract") {
        Some(node) => Some(Fit::read(node, pages, f)?),
        None => None,
    };
    let (optimum, infeasibility) = certificate_pins(layout, fit.as_ref())?;
    let pinned = match pin {
        LayoutPin::Optimum => optimum,
        LayoutPin::Infeasibility => infeasibility,
    };
    if sha256(certificate, f)? != pinned.ok_or(Error::Evidence)? {
        return Err(Error::Mismatch);
    }

    let bytes = json::parse(certificate, f)?;
    let certificate = Certificate::decode(&bytes, f)?;
    certificate.replay(f)?;
    let source = layout.digest("source_digest_sha256")?;
    let revision = &certificate.revision;
    if revision.revision_id != layout.text("revision_id")?
        || revision.generation != Some(layout.count("generation", f)?)
        || revision.source_tree != source
        || !certificate.inputs.iter().any(|x| x.digest == source)
        || certificate.output.role != "layout_frame"
        || certificate.output.digest != layout.digest("frame_digest_sha256")?
        || certificate.policy.policy_id != layout.text("policy_id")?
    {
        return Err(Error::Mismatch);
    }
    load_pins(&certificate, pins, f)?;
    let (table, digest, budget) = match (pin, &certificate.evidence, fit) {
        (LayoutPin::Optimum, Evidence::Join(join), _) => (join.table(f)?, join.table, pages),
        (LayoutPin::Infeasibility, Evidence::TooFull(bound), Some(fit)) => {
            fit.check_cases(bound, f)?;
            (bound.table(f)?, bound.table, fit.target)
        }
        _ => return Err(Error::Evidence),
    };
    let coverage = &certificate.coverage;
    if (coverage.covered, coverage.total) != (budget, budget)
        || count_population(coverage, pins, f)? != budget
    {
        return Err(Error::Inventory);
    }
    let measured = Request::of(&certificate, f)?.observe(pins, f)?;
    f.step(measured.len())?;
    if *measured != *table || sha256(&measured, f)? != digest {
        return Err(Error::Mismatch);
    }
    Ok(())
}

/// The optimum and infeasibility pins, if the layout may carry them.
///
/// Only an exact frame of an optimizing chooser can have either one.
fn certificate_pins(layout: Fields<'_>, fit: Option<&Fit<'_>>) -> R<(Option<D>, Option<D>)> {
    let optimizes = match layout.text("chooser_kind")? {
        "optimize" => true,
        "replay" => false,
        _ => return Err(Error::Syntax),
    };
    let exact = match layout.text("freshness")? {
        "exact" => true,
        "pending" => false,
        _ => return Err(Error::Syntax),
    };
    let agrees = match layout.text("profile")? {
        "word_replay" => !optimizes,
        "book_incremental" | "multilingual_fit" => optimizes,
        "flow_verify" => true,
        _ => return Err(Error::Syntax),
    };
    let optimum = layout.find("optimum_certificate_digest_sha256");
    let optimum = optimum.map(json::digest).transpose()?;
    let (cost, infeasibility) = match fit.map(|fit| &fit.outcome) {
        Some(Outcome::Feasible { certificate }) => (*certificate, None),
        Some(Outcome::TooFull { certificate, .. }) => (None, Some(*certificate)),
        None => (None, None),
    };
    let claimed = optimum.or(cost);
    let any = claimed.or(infeasibility).is_some();
    if !agrees
        || !optimizes && (any || fit.is_some())
        || !exact && any
        || cost.is_some() && cost != claimed
        || optimum.is_some() && optimum == infeasibility
    {
        return Err(Error::Mismatch);
    }
    Ok((claimed, infeasibility))
}

enum Outcome {
    Feasible { certificate: Option<D> },
    TooFull { reduction: i128, certificate: D },
}

struct Fit<'a> {
    target: u64,
    /// `(slot_id, candidate_id)` pairs in order.
    wordings: V<(&'a str, &'a str)>,
    outcome: Outcome,
}

impl<'a> Fit<'a> {
    fn read(node: JsonRef<'a>, pages: u64, f: &mut Fuel) -> R<Self> {
        let required = [
            "target_page_count",
            "script_direction",
            "mirror_spreads",
            "cjk_kinsoku_mode",
            "micro_typography_bounds",
            "wording_candidates",
            "fit_outcome",
        ];
        let o = closed(node, &required, &[], f)?;
        let target = o.count("target_page_count", f)?;
        let mut wordings = V::new();
        let mut chosen = V::new();
        for x in o.items("wording_candidates")? {
            let required = [
                "slot_id",
                "candidate_id",
                "chosen",
                "width_delta_sp",
                "source_authority",
            ];
            let o = closed(x, &required, &["text_digest_sha256"], f)?;
            o.tag("source_authority", "caller_supplied")?;
            let (slot, name) = (o.text("slot_id")?, o.text("candidate_id")?);
            require(slot.len() <= 63 && item_id(slot) && !slot.contains(':'))?;
            require(name.len() <= 64 && item_id(name) && name.len() > 5)?;
            require(name.starts_with("cand_"))?;
            wordings.push((slot, name), f)?;
            if o.flag("chosen")? {
                chosen.push(slot, f)?;
            }
        }
        unique(chosen.iter(), f)?;
        let node = o.at("fit_outcome")?;
        let outcome = match node.get("kind").map(json::text) {
            Some(Ok("feasible")) => {
                let optional = ["cost_certificate_digest_sha256"];
                let required = ["kind", "achieved_pages", "overflow_boxes"];
                let o = closed(node, &required, &optional, f)?;
                let achieved = o.count("achieved_pages", f)?;
                if achieved != target || pages != target || o.count("overflow_boxes", f)? != 0 {
                    return Err(Error::Mismatch);
                }
                let certificate = o.find(optional[0]).map(json::digest).transpose()?;
                Outcome::Feasible { certificate }
            }
            Some(Ok("too_full")) => {
                let required = [
                    "kind",
                    "minimum_achievable_pages",
                    "required_reduction_sp",
                    "infeasibility_certificate_digest_sha256",
                ];
                let o = closed(node, &required, &[], f)?;
                let least = o.count("minimum_achievable_pages", f)?;
                let reduction = i128::from(o.count("required_reduction_sp", f)?);
                if least <= target || pages != least || reduction == 0 {
                    return Err(Error::Mismatch);
                }
                Outcome::TooFull {
                    reduction,
                    certificate: o.digest("infeasibility_certificate_digest_sha256")?,
                }
            }
            _ => return Err(Error::Syntax),
        };
        Ok(Self {
            target,
            wordings: unique(wordings.iter().copied(), f)?,
            outcome,
        })
    }

    /// Require one domain case for each wording and the exact excess height.
    fn check_cases(&self, bound: &TooFull<'_>, f: &mut Fuel) -> R<()> {
        let Outcome::TooFull { reduction, .. } = self.outcome else {
            return Err(Error::Evidence);
        };
        let budget = BigRational::from_wire(bound.budget, f)?;
        let excess = BigRational::from_wire(bound.required, f)?.sub(&budget, f)?;
        if excess != BigRational::integer(reduction, f)? {
            return Err(Error::Mismatch);
        }
        let cases = bound.cases.iter().filter_map(|x| x.0.split_once(':'));
        let cases = unique(cases, f)?;
        for pair in self.wordings.iter() {
            f.step(rounds(cases.len()))?;
            cases.binary_search(pair).map_err(|_| Error::Inventory)?;
        }
        Ok(())
    }
}

impl Emit for Candidate<'_> {
    fn emit(&self, w: &mut Writer<'_>) -> R<()> {
        w.object(|w| {
            w.field("breaks", &*self.breaks)?;
            w.field("prefix_cost", &self.prefix)?;
            w.field("span_cost", &self.span)?;
            w.field("state_in", self.state_in)?;
            w.field("state_out", self.state_out)?;
            w.field("suffix_cost", &self.suffix)?;
            w.field("total_cost", &self.total)
        })
    }
}
impl Join<'_> {
    fn table(&self, f: &mut Fuel) -> R<Buf> {
        canonical(&Table::Join(self), f)
    }
}
impl TooFull<'_> {
    fn emit_cases(&self, w: &mut Writer<'_>) -> R<()> {
        w.array(|w| {
            self.cases.iter().try_for_each(|(id, height)| {
                w.object(|w| {
                    w.field("min_height", height)?;
                    w.field("variant_id", *id)
                })
            })
        })
    }
    fn table(&self, f: &mut Fuel) -> R<Buf> {
        canonical(&Table::TooFull(self), f)
    }
}

/// What a measurement of the document can produce again.
enum Table<'a> {
    Join(&'a Join<'a>),
    TooFull(&'a TooFull<'a>),
}

impl Emit for Table<'_> {
    fn emit(&self, w: &mut Writer<'_>) -> R<()> {
        w.object(|w| match self {
            Self::Join(x) => {
                w.field("candidates", &*x.candidates)?;
                w.optional("least_outside_window", &x.least_outside)?;
                w.field("prefix_cut", &x.prefix_cut)?;
                w.field("suffix_cut", &x.suffix_cut)
            }
            Self::TooFull(x) => {
                w.field("available_budget", &x.budget)?;
                w.key("domain_cases")?;
                x.emit_cases(w)
            }
        })
    }
}

impl Emit for Join<'_> {
    fn emit(&self, w: &mut Writer<'_>) -> R<()> {
        w.object(|w| {
            w.field("candidates", &*self.candidates)?;
            w.field("chosen_breaks", &*self.chosen.breaks)?;
            w.field("chosen_prefix_cost", &self.chosen.prefix)?;
            w.field("chosen_span_cost", &self.chosen.span)?;
            w.field("chosen_state_in", self.chosen.state_in)?;
            w.field("chosen_state_out", self.chosen.state_out)?;
            w.field("chosen_suffix_cost", &self.chosen.suffix)?;
            w.field("chosen_total_cost", &self.chosen.total)?;
            w.field("kind", "cost_table_replay")?;
            w.optional("least_outside_window", &self.least_outside)?;
            w.field("mode", "two_table_join")?;
            w.field("prefix_cut", &self.prefix_cut)?;
            w.field("suffix_cut", &self.suffix_cut)?;
            w.field("table_digest_sha256", &self.table)
        })
    }
}
impl Emit for TooFull<'_> {
    fn emit(&self, w: &mut Writer<'_>) -> R<()> {
        w.object(|w| {
            w.field("available_budget", &self.budget)?;
            w.key("domain_cases")?;
            self.emit_cases(w)?;
            w.field("kind", "cost_table_replay")?;
            w.field("minimum_required_bound", &self.required)?;
            w.field("mode", "height_bound_infeasible")?;
            w.field("table_digest_sha256", &self.table)
        })
    }
}
