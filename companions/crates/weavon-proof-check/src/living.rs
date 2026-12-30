//! RFC 11 dependency replay and the exact paired sign test.

use crate::{
    Buf, D, Error, R, V,
    arithmetic::{BigRational, Fraction},
    coverage::{Blob, Tally},
    envelope::Envelope,
    grammar::{charge, item_id, require, rounds, unique},
    json::{self, Fields, Without, closed, decimal, each, hash, integer, is_null, items},
    text::casefold,
    wire::{ArtifactSchema, ClaimKind, CoverageUnit, names},
};
use alloc::collections::BinaryHeap;
use core::cmp::Reverse;
use weavon_base::{Fuel, json::JsonRef};

const SAMPLE: usize = 120;

/// The exact two-sided sign test with a 95% interval for the median.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sign {
    /// `1`, `0` or `-1`, from the sum of the two middle values.
    pub direction: i8,
    pub p: Fraction,
    pub low: i128,
    pub high: i128,
    pub significant: bool,
}

/// Test at most 120 paired differences.
///
/// Zeros drop out. `None` means that fewer than six values remain.
pub fn paired_sign_95(xs: &[i128], f: &mut Fuel) -> R<Option<Sign>> {
    if xs.len() > SAMPLE {
        return Err(Error::Range);
    }
    f.step(xs.len())?;
    let mut sorted = V::new();
    for &x in xs.iter().filter(|&&x| x != 0) {
        sorted.push(x, f)?;
    }
    let n = sorted.len();
    f.step(n * 8)?;
    if n < 6 {
        return Ok(None);
    }
    sorted.sort_unstable();
    let positive = sorted.iter().filter(|&&x| x > 0).count();
    let rare = positive.min(n - positive);
    // Each product stays below 120 * 2^120, which fits in 127 bits.
    let all = 1u128 << n;
    let (mut choose, mut sum, mut tail, mut cut) = (1u128, 1u128, 1u128, 0);
    for k in 1..=n / 2 {
        choose = choose * (n - k + 1) as u128 / k as u128;
        sum += choose;
        if k <= rare {
            tail = sum;
        }
        if 40 * sum <= all {
            cut = k;
        }
    }
    let twice = (2 * tail).min(all);
    let shift = twice.trailing_zeros().min(n as u32);
    let whole = |x: u128| i128::try_from(x >> shift).map_err(|_| Error::Range);
    Ok(Some(Sign {
        direction: sorted[(n - 1) / 2].saturating_add(sorted[n / 2]).signum() as i8,
        p: Fraction {
            num: whole(twice)?,
            den: whole(all)?,
        },
        low: sorted[cut],
        high: sorted[n - 1 - cut],
        significant: 20 * twice <= all,
    }))
}

names! {
    Kind {
        SourceCell = "source_cell",
        Fact = "ixbrl_fact",
        Formula = "formula",
        TableCell = "table_cell",
        ChartDatum = "chart_datum",
        Statistic = "statistical_assertion",
        Prose = "prose_claim",
        Citation = "citation",
    }
    Rule {
        Sum = "sum",
        Difference = "difference",
        Ratio = "ratio",
        Unsupported = "unsupported",
        Copy = "copy",
        Rounded = "rounded",
        Plot = "plot",
        SignTest = "sign_test",
        Describes = "describes",
        Cites = "cites",
    }
    /// In the byte order of the names, which is the order of the report.
    AlertKind {
        CitationReview = "citation_review",
        DirectionFlip = "direction_flip",
        InsufficientSample = "insufficient_sample",
        ProseMismatch = "prose_mismatch",
        SignificanceFlip = "significance_flip",
        SignificanceMismatch = "significance_mismatch",
        TextReview = "text_review",
        UnsupportedFormula = "unsupported_formula",
        UpstreamBlocked = "upstream_blocked",
    }
}

type Alert<'a> = (&'a str, AlertKind);

impl Kind {
    fn root(self) -> bool {
        matches!(self, Self::SourceCell | Self::Fact)
    }
    fn numeric(self) -> bool {
        !matches!(self, Self::Statistic | Self::Prose | Self::Citation)
    }
}

/// The value of one node before or after the update.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Missing,
    Number(i128),
    Test(Sign),
    Claim {
        direction: i8,
        significant: bool,
        text: D,
    },
    Support([D; 3]),
}

impl Side {
    fn read(kind: Kind, node: JsonRef<'_>, f: &mut Fuel) -> R<Self> {
        match kind {
            Kind::Prose => {
                let required = ["direction", "claims_significance", "text_sha256"];
                let o = closed(node, &required, &[], f)?;
                Ok(Self::Claim {
                    direction: direction(o)?,
                    significant: o.flag("claims_significance")?,
                    text: o.digest("text_sha256")?,
                })
            }
            Kind::Citation => {
                let required = ["edition_sha256", "support_sha256", "text_sha256"];
                let o = closed(node, &required, &[], f)?;
                let [edition, support, text] = required.map(|key| o.digest(key));
                Ok(Self::Support([edition?, support?, text?]))
            }
            _ if is_null(node) && !kind.root() => Ok(Self::Missing),
            Kind::Statistic => {
                let required = ["direction", "p", "ci_low", "ci_high", "significant"];
                let o = closed(node, &required, &[], f)?;
                Ok(Self::Test(Sign {
                    direction: direction(o)?,
                    p: json::fraction(o.at("p")?, f)?,
                    low: decimal(o.text("ci_low")?, f)?,
                    high: decimal(o.text("ci_high")?, f)?,
                    significant: o.flag("significant")?,
                }))
            }
            _ => Ok(Self::Number(decimal(json::text(node)?, f)?)),
        }
    }
    fn direction(self) -> i8 {
        match self {
            Self::Number(x) => x.signum() as i8,
            Self::Test(Sign { direction, .. }) | Self::Claim { direction, .. } => direction,
            Self::Missing | Self::Support(_) => 0,
        }
    }
}

fn direction(o: Fields<'_>) -> R<i8> {
    match o.text("direction")? {
        "up" => Ok(1),
        "down" => Ok(-1),
        "flat" => Ok(0),
        _ => Err(Error::Syntax),
    }
}

struct Node<'a> {
    id: &'a str,
    kind: Kind,
    file: &'a str,
    part: &'a str,
    /// The series and point of a chart datum.
    mark: Option<(u64, u64)>,
    /// The unit and power of ten of a number.
    unit: Option<(&'a str, i128)>,
    sides: [Side; 2],
    raw: JsonRef<'a>,
}

struct Edge<'a> {
    rule: Rule,
    inputs: V<usize>,
    authority: Authority<'a>,
    rounding: Option<Rounding>,
    raw: JsonRef<'a>,
}

enum Authority<'a> {
    Formula,
    Confirmed { reviewer: &'a str, decision: D },
    History,
}

struct Rounding {
    scale: i128,
    even: bool,
}

struct Report<'a> {
    fields: Fields<'a>,
    /// `(name, digest)` pairs in name order.
    files: V<(&'a str, D)>,
    /// Nodes in identifier order.
    nodes: V<Node<'a>>,
    /// The edge that computes each node, in the same order.
    edges: V<Option<Edge<'a>>>,
    /// `(input, target)` pairs in order.
    uses: V<(usize, usize)>,
}

fn file_id(s: &str) -> bool {
    let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-');
    s.rsplit_once('.').is_some_and(|(name, extension)| {
        name.len() <= 120
            && name.starts_with(|c: char| c.is_ascii_alphanumeric())
            && name.bytes().all(plain)
            && matches!(
                extension,
                "docx" | "xlsx" | "pptx" | "tex" | "pdf" | "xhtml"
            )
    })
}

fn scale(node: JsonRef<'_>, f: &mut Fuel) -> R<i128> {
    let scale = integer(node, f)?;
    if (-30..=30).contains(&scale) {
        Ok(scale)
    } else {
        Err(Error::Range)
    }
}

/// A positive decimal without a leading zero, below 2^32.
fn index(s: &str) -> bool {
    s.starts_with(|c: char| matches!(c, '1'..='9'))
        && s.bytes().all(|b| b.is_ascii_digit())
        && s.parse::<u32>().is_ok()
}

/// A sheet and a cell inside the XLSX grid.
fn cell(part: &str) -> bool {
    let Some((sheet, cell)) = part.split_once('/') else {
        return false;
    };
    let forbidden = |c: char| {
        c.is_ascii_control() || matches!(c, '#' | ':' | '/' | '*' | '?' | '\\' | '[' | ']')
    };
    let letters = cell.bytes().take_while(u8::is_ascii_uppercase).count();
    let column = cell.bytes().take(letters.min(4));
    let column = column.fold(0u32, |n, b| n * 26 + u32::from(b - b'A') + 1);
    let row = &cell[letters..];
    !sheet.is_empty()
        && !sheet.contains(forbidden)
        && (1..=16384).contains(&column)
        && index(row)
        && row.parse().is_ok_and(|n: u32| n <= 1_048_576)
}

/// A page, a block or a heading path.
fn place(part: &str) -> bool {
    match part.split_at_checked(1) {
        Some(("p", rest)) => match rest.split_once("/b") {
            Some((page, block)) => index(page) && index(block),
            None => index(rest),
        },
        Some(("b", rest)) => index(rest),
        Some(("h", rest)) => rest.split('.').all(index),
        _ => false,
    }
}

impl<'a> Node<'a> {
    fn read(raw: JsonRef<'a>, f: &mut Fuel) -> R<Self> {
        let kind = Kind::read(raw.get("kind").ok_or(Error::Syntax)?)?;
        let mut required = V::new();
        required.extend_from_slice(&["kind", "id", "locator", "before", "after"], f)?;
        let extra: &[&str] = match kind {
            Kind::Statistic => &["test"],
            Kind::Prose | Kind::Citation => &[],
            Kind::ChartDatum => &["unit_id", "scale_pow10", "series", "point"],
            _ => &["unit_id", "scale_pow10"],
        };
        required.extend_from_slice(extra, f)?;
        let o = closed(raw, &required, &[], f)?;
        if kind == Kind::Statistic {
            o.tag("test", "paired_sign_95")?;
        }
        let (id, locator) = (o.text("id")?, o.text("locator")?);
        let (file, part) = locator.split_once('#').ok_or(Error::Syntax)?;
        let sheet = file.ends_with(".xlsx");
        f.step(locator.len())?;
        require(item_id(id) && locator.chars().count() <= 256)?;
        require(if sheet { cell(part) } else { place(part) })?;
        if matches!(kind, Kind::SourceCell | Kind::Formula) && !sheet
            || kind == Kind::ChartDatum && sheet
            || (kind == Kind::Fact) != file.ends_with(".xhtml")
        {
            return Err(Error::Type);
        }
        let unit = if kind.numeric() {
            let unit = o.text("unit_id")?;
            require(item_id(unit))?;
            Some((unit, scale(o.at("scale_pow10")?, f)?))
        } else {
            None
        };
        let mark = if kind == Kind::ChartDatum {
            let mark = (o.count("series", f)?, o.count("point", f)?);
            if mark.0.max(mark.1) > u64::from(u32::MAX) {
                return Err(Error::Range);
            }
            Some(mark)
        } else {
            None
        };
        Ok(Self {
            id,
            kind,
            file,
            part,
            mark,
            unit,
            sides: [
                Side::read(kind, o.at("before")?, f)?,
                Side::read(kind, o.at("after")?, f)?,
            ],
            raw,
        })
    }
}

impl<'a> Report<'a> {
    fn read(root: JsonRef<'a>, f: &mut Fuel) -> R<Self> {
        let required = [
            "schema",
            "schema_version",
            "revision_id",
            "generation",
            "read_set",
            "nodes",
            "edges",
            "evaluation_order",
            "alerts",
            "commit",
            "reviews",
        ];
        let o = closed(root, &required, &["certificate"], f)?;
        o.tag("schema", ArtifactSchema::LivingGraph.name())?;
        o.tag("schema_version", "1.0")?;
        require(item_id(o.text("revision_id")?))?;

        let reads = [
            "revisions",
            "absent",
            "number_graph_sha256",
            "dependent_ids",
            "project_id",
            "derivations",
            "text_inventory",
        ];
        let reads = closed(o.at("read_set")?, &reads, &[], f)?;
        let files = read_files(reads, f)?;
        let mut nodes = V::new();
        for x in o.items("nodes")? {
            nodes.push(Node::read(x, f)?, f)?;
        }
        require(!nodes.is_empty())?;
        unique(nodes.iter().map(|x| x.id), f)?;
        nodes.sort_unstable_by_key(|x| x.id);
        let mut report = Self {
            fields: o,
            files,
            nodes,
            edges: V::new(),
            uses: V::new(),
        };
        for _ in 0..report.nodes.len() {
            report.edges.push(None, f)?;
        }
        report.check_sites(f)?;
        report.check_text_inventory(reads, f)?;
        report.read_edges(f)?;
        let mut dependents = reads.items("dependent_ids")?;
        for node in report.nodes.iter().filter(|x| !x.kind.root()) {
            if dependents.next().map(json::text) != Some(Ok(node.id)) {
                return Err(Error::Inventory);
            }
        }
        if dependents.next().is_some() {
            return Err(Error::Inventory);
        }
        Ok(report)
    }

    fn find(&self, id: &str, f: &mut Fuel) -> R<usize> {
        f.step(rounds(self.nodes.len()))?;
        let at = self.nodes.binary_search_by_key(&id, |x| x.id);
        at.map_err(|_| Error::Unbound)
    }

    fn file(&self, name: &str) -> R<D> {
        let at = self.files.binary_search_by_key(&name, |x| x.0);
        Ok(self.files[at.map_err(|_| Error::Unbound)?].1)
    }

    /// Reject unknown files, repeated places and places inside other places.
    fn check_sites(&self, f: &mut Fuel) -> R<()> {
        let mut aliases = V::new();
        let mut places = V::new();
        for node in self.nodes.iter() {
            self.file(node.file)?;
            aliases.push((node.file, casefold(node.part, f)?, node.mark), f)?;
            if !node.file.ends_with(".xlsx") {
                places.push((node.file, node.part, node.mark), f)?;
            }
        }
        unique(aliases.iter().map(|x| (x.0, &x.1[..], x.2)), f)?;
        let places = unique(places.iter().copied(), f)?;
        let used = |file: &str, part: &str| {
            let at = places.partition_point(|x| (x.0, x.1) < (file, part));
            places.get(at).is_some_and(|x| (x.0, x.1) == (file, part))
        };
        for &(file, part, mark) in places.iter() {
            f.step(part.len())?;
            let mut parent = part;
            while let Some((head, _)) = parent.rsplit_once(['.', '/']) {
                if used(file, head) {
                    return Err(Error::Syntax);
                }
                parent = head;
            }
            if mark.is_some() && places.binary_search(&(file, part, None)).is_ok() {
                return Err(Error::Syntax);
            }
        }
        Ok(())
    }

    fn check_text_inventory(&self, reads: Fields<'_>, f: &mut Fuel) -> R<()> {
        let mut rows = reads.items("text_inventory")?;
        let texts = self.nodes.iter();
        for node in texts.filter(|x| matches!(x.kind, Kind::Prose | Kind::Citation)) {
            let row = rows.next().ok_or(Error::Inventory)?;
            let o = closed(row, &["node_id", "locator", "before_sha256"], &[], f)?;
            let before = node.raw.get("before").ok_or(Error::Syntax)?;
            if o.text("node_id")? != node.id
                || o.text("locator")?.split_once('#') != Some((node.file, node.part))
                || o.digest("before_sha256")? != hash(&before, f)?
            {
                return Err(Error::Inventory);
            }
        }
        if rows.next().is_some() {
            return Err(Error::Inventory);
        }
        Ok(())
    }

    fn read_edges(&mut self, f: &mut Fuel) -> R<()> {
        for raw in self.fields.items("edges")? {
            let required = ["target", "inputs", "rule", "authority"];
            let o = closed(raw, &required, &["rounding"], f)?;
            let target = self.find(o.text("target")?, f)?;
            let mut inputs = V::new();
            for x in o.items("inputs")? {
                inputs.push(self.find(json::text(x)?, f)?, f)?;
            }
            unique(inputs.iter(), f)?;
            let edge = Edge {
                rule: Rule::read(o.at("rule")?)?,
                authority: Authority::read(o.at("authority")?, f)?,
                rounding: match o.find("rounding") {
                    Some(node) => Some(Rounding::read(node, f)?),
                    None => None,
                },
                inputs,
                raw,
            };
            self.check_edge(target, &edge, f)?;
            for &input in edge.inputs.iter() {
                self.uses.push((input, target), f)?;
            }
            if self.edges[target].replace(edge).is_some() {
                return Err(Error::Syntax);
            }
        }
        let pairs = self.nodes.iter().zip(self.edges.iter());
        for (node, edge) in pairs {
            if node.kind.root() == edge.is_some() {
                return Err(Error::Inventory);
            }
        }
        self.uses = unique(self.uses.iter().copied(), f)?;
        Ok(())
    }

    fn check_edge(&self, target: usize, edge: &Edge<'a>, f: &mut Fuel) -> R<()> {
        let node = &self.nodes[target];
        let inputs = || edge.inputs.iter().map(|&at| &self.nodes[at]);
        f.step(edge.inputs.len())?;
        let (kind, arity) = match edge.rule {
            Rule::Sum => (Kind::Formula, 1..=usize::MAX),
            Rule::Unsupported => (Kind::Formula, 0..=usize::MAX),
            Rule::Difference | Rule::Ratio => (Kind::Formula, 2..=2),
            Rule::Copy | Rule::Rounded => (Kind::TableCell, 1..=1),
            Rule::Plot => (Kind::ChartDatum, 1..=1),
            Rule::SignTest => (Kind::Statistic, 1..=SAMPLE),
            Rule::Describes => (Kind::Prose, 1..=1),
            Rule::Cites => (Kind::Citation, 1..=1),
        };
        let words = matches!(edge.rule, Rule::Describes | Rule::Cites);
        let formula = matches!(edge.authority, Authority::Formula);
        let operand = |x: &Node<'_>| x.kind.numeric() || words && x.kind == Kind::Statistic;
        if node.kind != kind
            || !arity.contains(&edge.inputs.len())
            || formula != (kind == Kind::Formula)
            || (edge.rule == Rule::Rounded) != edge.rounding.is_some()
            || !inputs().all(operand)
        {
            return Err(Error::Type);
        }
        let local = |x: &Node<'_>| x.file == node.file;
        let in_cell = |x: &Node<'_>| x.kind != Kind::ChartDatum && x.kind != Kind::Fact;
        if kind == Kind::Formula && !inputs().all(|x| local(x) && in_cell(x)) {
            return Err(Error::Type);
        }
        if kind == Kind::TableCell && !inputs().all(local) {
            let confirmed = matches!(edge.authority, Authority::Confirmed { .. });
            if !confirmed || edge.rule == Rule::Rounded && node.file.ends_with(".xlsx") {
                return Err(Error::Evidence);
            }
        }
        let unit = |x: &'_ Node<'a>| -> Option<&'a str> { x.unit.map(|unit| unit.0) };
        let first = inputs().next();
        let agrees = match (edge.rule, &edge.rounding) {
            (Rule::Describes | Rule::Cites | Rule::Unsupported, _) => true,
            (Rule::Rounded, Some(rounding)) => {
                let scale = node.unit.map(|unit| unit.1);
                first.and_then(unit) == unit(node) && scale == Some(rounding.scale)
            }
            (Rule::Ratio, _) => {
                unit(node) == Some("ratio") && inputs().all(|x| unit(x) == first.and_then(unit))
            }
            (Rule::SignTest, _) => inputs().all(|x| x.unit == first.and_then(|x| x.unit)),
            _ => inputs().all(|x| x.unit == node.unit),
        };
        if agrees { Ok(()) } else { Err(Error::Type) }
    }

    /// Order the nodes by dependency and then by identifier.
    fn order(&self, f: &mut Fuel) -> R<V<usize>> {
        let mut waiting = V::new();
        let mut ready = V::new();
        ready.try_reserve_exact(self.nodes.len(), f)?;
        for (at, edge) in self.edges.iter().enumerate() {
            let inputs = edge.as_ref().map_or(0, |edge| edge.inputs.len());
            waiting.push(inputs, f)?;
            if inputs == 0 {
                ready.push(Reverse(at), f)?;
            }
        }
        let mut order = V::new();
        let mut ready = BinaryHeap::from(ready.into_vec());
        let rounds = rounds(self.nodes.len());
        while let Some(Reverse(at)) = ready.pop() {
            f.step(rounds)?;
            order.push(at, f)?;
            let start = self.uses.partition_point(|x| x.0 < at);
            for &(_, target) in self.uses[start..].iter().take_while(|x| x.0 == at) {
                f.step(1)?;
                waiting[target] -= 1;
                if waiting[target] == 0 {
                    ready.push(Reverse(target));
                }
            }
        }
        let mut reported = self.fields.items("evaluation_order")?;
        let same = |&at: &usize| reported.next().map(json::text) == Some(Ok(self.nodes[at].id));
        let ordered = order.len() == self.nodes.len() && order.iter().all(same);
        if !ordered || reported.next().is_some() {
            return Err(Error::Mismatch);
        }
        Ok(order)
    }

    /// Require that no two operands share a source observation.
    fn check_observations(&self, inputs: &[usize], f: &mut Fuel) -> R<()> {
        let mut roots = V::new();
        for &operand in inputs {
            let mut open = V::new();
            let mut seen = V::new();
            f.step(self.nodes.len())?;
            for _ in 0..self.nodes.len() {
                seen.push(false, f)?;
            }
            open.push(operand, f)?;
            while let Some(at) = open.pop() {
                f.step(1)?;
                if core::mem::replace(&mut seen[at], true) {
                    continue;
                }
                match &self.edges[at] {
                    Some(edge) => open.extend_from_slice(&edge.inputs, f)?,
                    None => roots.push(at, f)?,
                }
            }
        }
        match unique(roots.iter(), f) {
            Err(Error::Syntax) => Err(Error::Evidence),
            checked => checked.map(|_| ()),
        }
    }

    fn arithmetic(&self, target: usize, edge: &Edge<'_>, xs: &[i128], f: &mut Fuel) -> R<Side> {
        let mut exact = V::new();
        for &x in xs {
            exact.push(BigRational::integer(x, f)?, f)?;
        }
        let scale = |at: usize| self.nodes[at].unit.map_or(0, |unit| unit.1);
        let result = match (edge.rule, &edge.rounding, &exact[..]) {
            (Rule::Difference, _, [a, b]) => a.sub(b, f)?,
            (Rule::Ratio, _, [a, b]) => {
                let shift = scale(edge.inputs[0]) - scale(edge.inputs[1]) - scale(target);
                a.div(b, f)?.shift10(shift, f)?
            }
            (Rule::Rounded, Some(rounding), [x]) => {
                let shift = scale(edge.inputs[0]) - scale(target);
                round(&x.shift10(shift, f)?, rounding.even, f)?
            }
            (_, _, all) => {
                let mut sum = BigRational::integer(0, f)?;
                for x in all {
                    sum = sum.add(x, f)?;
                }
                sum
            }
        };
        match result.to_wire(f)? {
            Fraction { num, den: 1 } => Ok(Side::Number(num)),
            _ => Err(Error::Mismatch),
        }
    }

    /// Compute both sides of one node that has numeric operands.
    fn compute(
        &self,
        at: usize,
        edge: &Edge<'_>,
        values: &[[Side; 2]],
        mut alert: impl FnMut(AlertKind, &mut Fuel) -> R<()>,
        f: &mut Fuel,
    ) -> R<[Side; 2]> {
        if edge.rule == Rule::SignTest {
            self.check_observations(&edge.inputs, f)?;
        }
        if edge.rule == Rule::Unsupported {
            alert(AlertKind::UnsupportedFormula, f)?;
            return Ok([Side::Missing; 2]);
        }
        let mut operands = [V::new(), V::new()];
        for &input in edge.inputs.iter() {
            for (side, value) in operands.iter_mut().zip(values[input]) {
                if let Side::Number(x) = value {
                    side.push(x, f)?;
                }
            }
        }
        if operands.iter().any(|side| side.len() != edge.inputs.len()) {
            alert(AlertKind::UpstreamBlocked, f)?;
            return Ok([Side::Missing; 2]);
        }
        let [old, new] = &operands;
        if edge.rule != Rule::SignTest {
            return Ok([
                self.arithmetic(at, edge, old, f)?,
                self.arithmetic(at, edge, new, f)?,
            ]);
        }
        let tests = [paired_sign_95(old, f)?, paired_sign_95(new, f)?];
        if let [Some(old), Some(new)] = tests {
            if old.direction != new.direction {
                alert(AlertKind::DirectionFlip, f)?;
            }
            if old.significant != new.significant {
                alert(AlertKind::SignificanceFlip, f)?;
            }
        } else {
            alert(AlertKind::InsufficientSample, f)?;
        }
        Ok(tests.map(|test| test.map_or(Side::Missing, Side::Test)))
    }

    /// Replay each value. Return the raised alerts and the changed files.
    fn replay(&self, f: &mut Fuel) -> R<(V<Alert<'a>>, V<&'a str>)> {
        let order = self.order(f)?;
        let mut values = V::new();
        for _ in 0..self.nodes.len() {
            values.push([Side::Missing; 2], f)?;
        }
        let mut alerts = V::new();
        let mut changed = V::new();
        for &at in order.iter() {
            let node = &self.nodes[at];
            let alert = |kind, f: &mut Fuel| Ok(alerts.push((node.id, kind), f)?);
            match &self.edges[at] {
                Some(edge) if matches!(node.kind, Kind::Prose | Kind::Citation) => {
                    check_text(node, values[edge.inputs[0]], alert, f)?;
                }
                Some(edge) => {
                    values[at] = self.compute(at, edge, &values, alert, f)?;
                    if values[at] != node.sides {
                        return Err(Error::Mismatch);
                    }
                }
                None => values[at] = node.sides,
            }
            if node.sides[0] != node.sides[1] {
                if node.kind == Kind::Fact {
                    return Err(Error::Evidence);
                }
                changed.push(node.file, f)?;
            }
        }
        Ok((unique(alerts.iter().copied(), f)?, changed))
    }

    fn snapshot(&self, f: &mut Fuel) -> R<D> {
        let o = self.fields;
        hash(
            &(o.at("revision_id")?, o.at("generation")?, o.at("read_set")?),
            f,
        )
    }

    /// Check the alerts and reviews. Return the alerts that no one reviewed.
    fn check_reviews(&self, snapshot: D, alerts: &[Alert<'a>], f: &mut Fuel) -> R<V<Alert<'a>>> {
        let o = self.fields;
        let mut reported = o.items("alerts")?;
        for &(id, kind) in alerts {
            let row = reported.next().ok_or(Error::Mismatch)?;
            let row = closed(row, &["node_id", "kind"], &[], f)?;
            if row.text("node_id")? != id || AlertKind::read(row.at("kind")?)? != kind {
                return Err(Error::Mismatch);
            }
        }
        if reported.next().is_some() {
            return Err(Error::Mismatch);
        }
        let mut open = V::new();
        let mut rest = alerts.iter().copied().peekable();
        for row in o.items("reviews")? {
            let required = ["node_id", "kind", "reviewer", "decision", "decision_sha256"];
            let row = closed(row, &required, &[], f)?;
            row.tag("decision", "approved")?;
            require(item_id(row.text("reviewer")?))?;
            let key = (row.text("node_id")?, AlertKind::read(row.at("kind")?)?);
            let reviewable = matches!(
                key.1,
                AlertKind::DirectionFlip
                    | AlertKind::SignificanceFlip
                    | AlertKind::CitationReview
                    | AlertKind::TextReview
            );
            while let Some(alert) = rest.next_if(|alert| *alert < key) {
                open.push(alert, f)?;
            }
            if !reviewable || rest.next_if_eq(&key).is_none() {
                return Err(Error::Evidence);
            }
            let binding = each(|w| {
                w.item("approve")?;
                w.item(&snapshot)?;
                w.item(key.0)?;
                w.item(&key.1)?;
                w.item(&row.at("reviewer")?)?;
                ["nodes", "edges", "alerts"]
                    .iter()
                    .try_for_each(|key| w.item(&o.at(key)?))
            });
            if row.digest("decision_sha256")? != hash(&binding, f)? {
                return Err(Error::Mismatch);
            }
        }
        for alert in rest {
            open.push(alert, f)?;
        }
        Ok(open)
    }

    fn check_decisions(&self, snapshot: D, f: &mut Fuel) -> R<()> {
        for (at, edge) in self.edges.iter().enumerate() {
            let Some(edge) = edge else { continue };
            let Authority::Confirmed { reviewer, decision } = edge.authority else {
                continue;
            };
            let sites = each(|w| {
                let mut all = edge.inputs.iter().chain([&at]);
                all.try_for_each(|&at| w.item(&self.nodes[at].raw))
            });
            let binding = each(|w| {
                w.item("confirm")?;
                w.item(&snapshot)?;
                w.item(&Without(edge.raw, Some("authority")))?;
                w.item(&sites)?;
                w.item(reviewer)
            });
            if decision != hash(&binding, f)? {
                return Err(Error::Mismatch);
            }
        }
        Ok(())
    }

    /// Replay the publication of one complete generation.
    fn check_commit(
        &self,
        snapshot: D,
        open: &[Alert<'_>],
        changed: V<&'a str>,
        f: &mut Fuel,
    ) -> R<()> {
        let o = self.fields;
        let required = [
            "outcome",
            "reason",
            "rechecked_tree_sha256",
            "staged",
            "failed_file",
            "visible_generation",
            "visible",
        ];
        let commit = closed(o.at("commit")?, &required, &[], f)?;
        let generation = o.count("generation", f)?;
        let writes = self.writes(changed, f)?;
        let reason = commit.text("reason")?;
        let unsupported = |x: &Alert<'_>| x.1 == AlertKind::UnsupportedFormula;
        let replayed = if commit.digest("rechecked_tree_sha256")? != snapshot {
            ("refused", "stale_read")
        } else if open.iter().any(unsupported) {
            ("refused", "unevaluated_formula")
        } else if !open.is_empty() {
            ("refused", "review_required")
        } else if writes.is_empty() {
            ("unchanged", "none")
        } else if generation == u64::MAX {
            ("refused", "generation_exhausted")
        } else if matches!(reason, "stage_failure" | "swap_failure") {
            ("rolled_back", reason)
        } else {
            ("published", "none")
        };
        if (commit.text("outcome")?, reason) != replayed {
            return Err(Error::Mismatch);
        }
        let staged = commit.items("staged")?;
        let failed = commit.at("failed_file")?;
        let expected = match replayed {
            ("refused", _) => &[],
            (_, "stage_failure") => &writes[..staged.len().min(writes.len())],
            _ => &writes[..],
        };
        let next = (reason == "stage_failure").then(|| writes.get(staged.len()));
        match next {
            Some(Some(next)) if json::text(failed)? == *next => {}
            None if is_null(failed) => {}
            _ => return Err(Error::Mismatch),
        }
        if staged.len() != expected.len() {
            return Err(Error::Inventory);
        }
        let published = replayed.0 == "published";
        let mut visible = V::new();
        visible.extend_from_slice(&self.files, f)?;
        for (&name, row) in expected.iter().zip(staged) {
            let after = self.check_stage(snapshot, name, row, f)?;
            if let Ok(at) = visible.binary_search_by_key(&name, |x| x.0)
                && published
            {
                visible[at].1 = after;
            }
        }
        let next = generation.saturating_add(u64::from(published));
        let reported = commit.items("visible")?;
        if commit.count("visible_generation", f)? != next || reported.len() != visible.len() {
            return Err(Error::Mismatch);
        }
        for (&(name, digest), row) in visible.iter().zip(reported) {
            let row = closed(row, &["source_id", "digest_sha256"], &[], f)?;
            if row.text("source_id")? != name || row.digest("digest_sha256")? != digest {
                return Err(Error::Mismatch);
            }
        }
        Ok(())
    }

    /// Check one staged file and return its new digest.
    fn check_stage(&self, snapshot: D, name: &str, row: JsonRef<'_>, f: &mut Fuel) -> R<D> {
        let required = [
            "source_id",
            "before_sha256",
            "after_sha256",
            "receipt_sha256",
        ];
        let row = closed(row, &required, &[], f)?;
        let (before, after) = (row.digest("before_sha256")?, row.digest("after_sha256")?);
        let receipt = each(|w| {
            w.item("stage")?;
            w.item(&snapshot)?;
            w.item(name)?;
            w.item(&before)?;
            w.item(&after)?;
            let parts = ["nodes", "edges", "alerts", "reviews"];
            parts
                .iter()
                .try_for_each(|key| w.item(&self.fields.at(key)?))
        });
        if row.text("source_id")? != name
            || before != self.file(name)?
            || before == after
            || name.ends_with(".xhtml")
            || row.digest("receipt_sha256")? != hash(&receipt, f)?
        {
            return Err(Error::Mismatch);
        }
        Ok(after)
    }

    /// Add each derived PDF to the changed files.
    fn writes(&self, mut changed: V<&'a str>, f: &mut Fuel) -> R<V<&'a str>> {
        let mut links = V::new();
        let reads = self.fields.at("read_set")?;
        for x in items(reads.get("derivations").ok_or(Error::Syntax)?)? {
            let o = closed(x, &["source_id", "derived_id"], &[], f)?;
            links.push((o.text("source_id")?, o.text("derived_id")?), f)?;
        }
        require(links.is_sorted_by(|a, b| a < b))?;
        let edited = changed.len();
        for &(source, target) in links.iter() {
            f.step(edited + 1)?;
            self.file(source)?;
            self.file(target)?;
            require(source.ends_with(".tex") && target.ends_with(".pdf"))?;
            if changed[..edited].contains(&source) {
                changed.push(target, f)?;
            }
        }
        for (name, _) in self.files.iter() {
            let Some(stem) = name.strip_suffix(".tex") else {
                continue;
            };
            f.step(self.files.len() + links.len())?;
            let derived = |x: &&str| x.strip_suffix(".pdf") == Some(stem);
            if let Some(pdf) = self.files.iter().map(|x| x.0).find(derived)
                && !links.contains(&(*name, pdf))
            {
                return Err(Error::Inventory);
            }
        }
        charge(changed.len(), rounds(changed.len()), f)?;
        changed.sort_unstable();
        let mut writes: V<&str> = V::new();
        for &name in changed.iter() {
            if writes.last() != Some(&name) {
                writes.push(name, f)?;
            }
        }
        Ok(writes)
    }
}

/// Read the pinned files and reject a name that is repeated in any letter case.
fn read_files<'a>(reads: Fields<'a>, f: &mut Fuel) -> R<V<(&'a str, D)>> {
    require(item_id(reads.text("project_id")?))?;
    reads.digest("number_graph_sha256")?;
    let mut files = V::new();
    let mut names = V::new();
    for x in reads.items("revisions")? {
        let o = closed(x, &["source_id", "digest", "analysis"], &[], f)?;
        let analysis = o.at("analysis")?;
        let analysis = closed(analysis, &["segmentation_version"], &["fingerprint"], f)?;
        require(item_id(analysis.text("segmentation_version")?))?;
        analysis.find("fingerprint").map(json::digest).transpose()?;
        names.push(o.text("source_id")?, f)?;
        files.push((o.text("source_id")?, o.digest("digest")?), f)?;
    }
    let present = names.len();
    for x in reads.items("absent")? {
        names.push(json::text(x)?, f)?;
    }
    let ordered = |names: &[&str]| names.is_sorted_by(|a, b| a < b);
    require(present > 0 && ordered(&names[..present]) && ordered(&names[present..]))?;
    let mut folded = V::new();
    for name in names.iter() {
        require(file_id(name))?;
        folded.push(casefold(name, f)?, f)?;
    }
    unique(folded.iter().map(|x| &x[..]), f)?;
    Ok(files)
}

impl<'a> Authority<'a> {
    fn read(node: JsonRef<'a>, f: &mut Fuel) -> R<Self> {
        match json::text(node.get("kind").ok_or(Error::Syntax)?)? {
            "formula" => {
                closed(node, &["kind", "formula_sha256"], &[], f)?.digest("formula_sha256")?;
                Ok(Self::Formula)
            }
            "confirmed" => {
                let o = closed(node, &["kind", "reviewer", "decision_sha256"], &[], f)?;
                let reviewer = o.text("reviewer")?;
                require(item_id(reviewer))?;
                let decision = o.digest("decision_sha256")?;
                Ok(Self::Confirmed { reviewer, decision })
            }
            "history" => {
                let o = closed(node, &["kind", "period_pairs", "rivals"], &[], f)?;
                let mut periods = V::new();
                for x in o.items("period_pairs")? {
                    periods.push(json::digest(x)?, f)?;
                }
                unique(periods.iter(), f)?;
                require(periods.len() == 3 && o.count("rivals", f)? == 0)?;
                Ok(Self::History)
            }
            _ => Err(Error::Syntax),
        }
    }
}

impl Rounding {
    fn read(node: JsonRef<'_>, f: &mut Fuel) -> R<Self> {
        let required = ["precision", "display_scale_pow10", "tie_rule"];
        let o = closed(node, &required, &[], f)?;
        let precision = scale(o.at("precision")?, f)?;
        if precision < 0 {
            return Err(Error::Range);
        }
        Ok(Self {
            scale: scale(o.at("display_scale_pow10")?, f)? - precision,
            even: match o.text("tie_rule")? {
                "half_even" => true,
                "half_away_from_zero" => false,
                _ => return Err(Error::Syntax),
            },
        })
    }
}

fn round(x: &BigRational, even: bool, f: &mut Fuel) -> R<BigRational> {
    if x.signum() < 0 {
        return round(&x.neg(f)?, even, f)?.neg(f);
    }
    let half = BigRational::from_wire(Fraction { num: 1, den: 2 }, f)?;
    let raised = x.add(&half, f)?;
    let near = raised.floor(f)?;
    if even && raised.is_integer() && !near.mul(&half, f)?.is_integer() {
        return near.sub(&BigRational::integer(1, f)?, f);
    }
    Ok(near)
}

/// Compare one text node with its source and raise its alerts.
fn check_text(
    node: &Node<'_>,
    source: [Side; 2],
    mut alert: impl FnMut(AlertKind, &mut Fuel) -> R<()>,
    f: &mut Fuel,
) -> R<()> {
    if source.contains(&Side::Missing) {
        return alert(AlertKind::UpstreamBlocked, f);
    }
    let same = node.sides[0] == node.sides[1];
    let (
        Side::Claim { text: old, .. },
        Side::Claim {
            direction,
            significant,
            text: new,
        },
    ) = (node.sides[0], node.sides[1])
    else {
        if !same || source[0] != source[1] {
            alert(AlertKind::CitationReview, f)?;
        }
        return Ok(());
    };
    if source[0].direction() != source[1].direction() {
        alert(AlertKind::DirectionFlip, f)?;
    }
    if !same {
        if old == new {
            return Err(Error::Mismatch);
        }
        alert(AlertKind::TextReview, f)?;
    }
    if direction != source[1].direction() {
        alert(AlertKind::ProseMismatch, f)?;
    }
    if significant && !matches!(source[1], Side::Test(test) if test.significant) {
        alert(AlertKind::SignificanceMismatch, f)?;
    }
    Ok(())
}

/// What a fresh read of the project must repeat.
pub(crate) const FACTS: [&str; 7] = [
    "commit",
    "edges",
    "generation",
    "nodes",
    "read_set",
    "reviews",
    "revision_id",
];

/// Replay a report body and write the only certificate that it supports.
pub(crate) fn envelope(root: JsonRef<'_>, f: &mut Fuel) -> R<Buf> {
    let report = Report::read(root, f)?;
    let snapshot = report.snapshot(f)?;
    let (alerts, changed) = report.replay(f)?;
    let open = report.check_reviews(snapshot, &alerts, f)?;
    report.check_commit(snapshot, &open, changed, f)?;
    report.check_decisions(snapshot, f)?;

    let o = report.fields;
    let reads = o.at("read_set")?;
    let ids = reads.get("dependent_ids").ok_or(Error::Syntax)?;
    let total = items(ids)?.len() as u64;
    Envelope {
        claim: ClaimKind::AllDependentsAccounted,
        schema: ArtifactSchema::LivingGraph,
        producer: "weavon-living",
        policy: "living.atomic",
        revision_id: o.text("revision_id")?,
        generation: o.count("generation", f)?,
        source: Blob::of(&reads, f)?,
        result: Blob::of(&o.at("commit")?, f)?,
        report: Blob::of(&Without(root, Some("certificate")), f)?,
        inventory: Tally {
            unit: CoverageUnit::Dependent,
            source: "independent.dependents",
            population: hash(&ids, f)?,
            covered: total,
            total,
        },
    }
    .encode(f)
}
