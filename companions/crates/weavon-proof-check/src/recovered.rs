//! RFC 14 figure recovery, replayed from the reported model.

use crate::{
    Buf, D, Error, R, V,
    arithmetic::BigRational,
    coverage::{Blob, Tally},
    envelope::{CHECKER, CertificateName, listed, replay_profile, utf8},
    grammar::{charge, item_id, require, rounds, unique},
    json::{self, Decimals, Fields, Without, closed, decimal, digest, each, hash, integer},
    ledger::{Disposition, Entry, ItemKind, Ledger},
    text::visible,
    wire::{
        ArtifactSchema, Certificate, ClaimKind, CoverageUnit, Evidence, PolicyBinding,
        RevisionBinding, Version, names, nonempty,
    },
};
use core::cmp::Ordering;
use weavon_base::{Fuel, json::JsonRef};

names! {
    AtomKind {
        GlyphRun = "glyph_run",
        VectorPath = "vector_path",
        RasterImage = "raster_image",
        Clip = "clip",
    }
    Role {
        BodyText = "body_text",
        Heading = "heading",
        TableCell = "table_cell",
        TableRule = "table_rule",
        MathSymbol = "math_symbol",
        Footnote = "footnote",
        HeaderFooter = "header_footer",
        Caption = "caption",
        DataSeries = "figure_data_series",
        Axis = "figure_axis",
        Gridline = "figure_gridline",
        Legend = "figure_legend",
        Annotation = "figure_annotation",
        Node = "diagram_node",
        Connector = "diagram_connector",
        ClipBoundary = "clip_boundary",
        Artifact = "artifact",
    }
    AxisScale { Linear = "linear", Log = "log", Category = "category" }
}

impl Role {
    /// Roles that carry the data of a figure.
    fn data(self) -> bool {
        matches!(self, Self::DataSeries | Self::Node | Self::Connector)
    }
}

pub(crate) fn atom_id(s: &str) -> bool {
    let tail = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_';
    s.strip_prefix("a_")
        .is_some_and(|s| (1..=62).contains(&s.len()) && s.bytes().all(tail))
}
/// A positive integer below 2^32.
pub(crate) fn ordinal(o: Fields<'_>, key: &str, f: &mut Fuel) -> R<u64> {
    let n = o.count(key, f)?;
    if (1..=u64::from(u32::MAX)).contains(&n) {
        Ok(n)
    } else {
        Err(Error::Range)
    }
}

struct Atom<'a> {
    page: u64,
    id: &'a str,
    kind: AtomKind,
    owner: &'a str,
    role: Role,
    meaning: D,
}

impl<'a> Atom<'a> {
    fn read(node: JsonRef<'a>, f: &mut Fuel) -> R<Self> {
        let required = [
            "page",
            "atom_id",
            "kind",
            "owner_id",
            "role",
            "meaning_sha256",
        ];
        let o = closed(node, &required, &[], f)?;
        let (id, owner) = (o.text("atom_id")?, o.text("owner_id")?);
        require(atom_id(id) && item_id(owner))?;
        Ok(Self {
            page: ordinal(o, "page", f)?,
            id,
            kind: AtomKind::read(o.at("kind")?)?,
            owner,
            role: Role::read(o.at("role")?)?,
            meaning: o.digest("meaning_sha256")?,
        })
    }
}

/// One editable object: its identifier, its role and the hash of its meaning.
type Owner<'a> = (&'a str, Role, D);

/// Editable objects and the exact quantities that they use.
struct Figure<'a> {
    owners: V<Owner<'a>>,
    axes: V<(&'a str, AxisScale)>,
    /// Quantities in identifier order.
    quantities: V<Quantity<'a>>,
}

struct Quantity<'a> {
    id: &'a str,
    axis: &'a str,
    value: BigRational,
    used: bool,
    raw: JsonRef<'a>,
}

fn named<'a>(o: Fields<'a>, key: &str) -> R<&'a str> {
    let id = o.text(key)?;
    require(item_id(id))?;
    Ok(id)
}
fn label<'a>(o: Fields<'a>, key: &str, f: &mut Fuel) -> R<&'a str> {
    let text = o.text(key)?;
    require(visible(text, f)?)?;
    Ok(text)
}

impl<'a> Figure<'a> {
    fn read(model: JsonRef<'a>, source: D, f: &mut Fuel) -> R<Self> {
        let mut figure = Self {
            owners: V::new(),
            axes: V::new(),
            quantities: V::new(),
        };
        let kind = json::text(model.get("kind").ok_or(Error::Syntax)?)?;
        let parts: &[&str] = match kind {
            "schematic" => &["kind", "format", "details", "nodes", "connectors"],
            "waterfall" => &["kind", "format", "details", "axes", "number_graph", "bars"],
            "vector_plot" | "scientific" => &[
                "kind",
                "format",
                "details",
                "axes",
                "number_graph",
                "points",
            ],
            _ => return Err(Error::Syntax),
        };
        let o = closed(model, parts, &[], f)?;
        require(matches!(o.text("format")?, "DrawingML" | "TikZ" | "SVG"))?;
        if kind == "schematic" {
            figure.schematic(o, f)?;
        } else {
            figure.read_axes(o, f)?;
            figure.read_quantities(o.at("number_graph")?, source, f)?;
            if kind == "waterfall" {
                figure.waterfall(o, f)?;
            } else {
                figure.plot(o, kind == "vector_plot", f)?;
            }
            if figure.quantities.iter().any(|x| !x.used) {
                return Err(Error::Inventory);
            }
        }
        figure.details(o, f)?;
        unique(figure.owners.iter().map(|x| x.0), f)?;
        figure.owners.sort_unstable();
        Ok(figure)
    }

    fn own(&mut self, id: &'a str, role: Role, raw: JsonRef<'_>, f: &mut Fuel) -> R<()> {
        let meaning = hash(&raw, f)?;
        Ok(self.owners.push((id, role, meaning), f)?)
    }

    fn details(&mut self, o: Fields<'a>, f: &mut Fuel) -> R<()> {
        for x in o.items("details")? {
            let role = match json::text(x.get("kind").ok_or(Error::Syntax)?)? {
                "legend" => Role::Legend,
                "caption" => Role::Caption,
                "annotation" => Role::Annotation,
                "gridline" => Role::Gridline,
                _ => return Err(Error::Syntax),
            };
            let id = if role == Role::Gridline {
                let o = closed(x, &["id", "kind", "axis_id"], &[], f)?;
                self.scale(o.text("axis_id")?, f)?;
                named(o, "id")?
            } else {
                let o = closed(x, &["id", "kind", "text"], &[], f)?;
                label(o, "text", f)?;
                named(o, "id")?
            };
            self.own(id, role, x, f)?;
        }
        Ok(())
    }

    fn schematic(&mut self, o: Fields<'a>, f: &mut Fuel) -> R<()> {
        let mut nodes = V::new();
        for x in o.items("nodes")? {
            let o = closed(x, &["id", "label"], &[], f)?;
            label(o, "label", f)?;
            let id = named(o, "id")?;
            self.own(id, Role::Node, x, f)?;
            nodes.push(id, f)?;
        }
        require(nodes.len() >= 2)?;
        let nodes = unique(nodes.iter().copied(), f)?;
        for x in nonempty(o.at("connectors")?)? {
            let o = closed(x, &["id", "source", "target"], &[], f)?;
            let (source, target) = (o.text("source")?, o.text("target")?);
            f.step(2 * rounds(nodes.len()))?;
            let known = |id: &str| nodes.binary_search(&id).is_ok();
            if source == target || !known(source) || !known(target) {
                return Err(Error::Unbound);
            }
            self.own(named(o, "id")?, Role::Connector, x, f)?;
        }
        Ok(())
    }

    fn read_axes(&mut self, o: Fields<'a>, f: &mut Fuel) -> R<()> {
        for x in o.items("axes")? {
            let o = closed(x, &["id", "scale", "unit"], &[], f)?;
            named(o, "unit")?;
            let id = named(o, "id")?;
            self.own(id, Role::Axis, x, f)?;
            self.axes.push((id, AxisScale::read(o.at("scale")?)?), f)?;
        }
        require(self.axes.len() >= 2)?;
        unique(self.axes.iter().map(|x| x.0), f)?;
        Ok(())
    }

    fn scale(&self, axis: &str, f: &mut Fuel) -> R<AxisScale> {
        f.step(self.axes.len())?;
        let axis = self.axes.iter().find(|x| x.0 == axis);
        axis.map(|x| x.1).ok_or(Error::Unbound)
    }

    fn read_quantities(&mut self, graph: JsonRef<'a>, source: D, f: &mut Fuel) -> R<()> {
        let required = [
            "schema",
            "schema_version",
            "digest_sha256",
            "source_sha256",
            "quantities",
        ];
        let o = closed(graph, &required, &[], f)?;
        o.tag("schema", "weavon.number_graph")?;
        o.tag("schema_version", "1.0")?;
        o.digest("digest_sha256")?;
        if o.digest("source_sha256")? != source {
            return Err(Error::Mismatch);
        }
        let mut proofs = V::new();
        for x in nonempty(o.at("quantities")?)? {
            let required = [
                "id",
                "axis_id",
                "amount_i128",
                "scale_pow10",
                "raw_text",
                "source",
                "evidence_sha256",
            ];
            let o = closed(x, &required, &[], f)?;
            let origin = o.text("source")?;
            require(matches!(
                origin,
                "label" | "linked_table" | "singleton_calibration"
            ))?;
            proofs.push(o.digest("evidence_sha256")?, f)?;
            let amount = o.text("amount_i128")?;
            let power = integer(o.at("scale_pow10")?, f)?;
            if !(-30..=30).contains(&power) {
                return Err(Error::Range);
            }
            let value = BigRational::integer(decimal(amount, f)?, f)?.shift10(power, f)?;
            if !json::shows(o.text("raw_text")?, amount, power as i64, f)? {
                return Err(Error::Mismatch);
            }
            let axis = o.text("axis_id")?;
            match self.scale(axis, f)? {
                AxisScale::Linear => {}
                AxisScale::Log if value.signum() > 0 => {}
                _ => return Err(Error::Type),
            }
            let quantity = Quantity {
                id: named(o, "id")?,
                axis,
                value,
                used: false,
                raw: x,
            };
            self.quantities.push(quantity, f)?;
        }
        unique(proofs.iter(), f)?;
        unique(self.quantities.iter().map(|x| x.id), f)?;
        self.quantities.sort_unstable_by_key(|x| x.id);
        Ok(())
    }

    /// Resolve the quantities of one mark and bind them to its meaning.
    fn mark<const N: usize>(
        &mut self,
        o: Fields<'a>,
        raw: JsonRef<'a>,
        keys: [&str; N],
        f: &mut Fuel,
    ) -> R<[usize; N]> {
        let mut found = [0; N];
        for (at, key) in found.iter_mut().zip(keys) {
            f.step(rounds(self.quantities.len()))?;
            let id = o.text(key)?;
            let row = self.quantities.binary_search_by_key(&id, |x| x.id);
            *at = row.map_err(|_| Error::Unbound)?;
            self.quantities[*at].used = true;
        }
        let rows = found.iter().map(|&at| self.quantities[at].raw);
        let meaning = hash(&listed(|| [raw].into_iter().chain(rows.clone())), f)?;
        let id = named(o, "id")?;
        self.owners.push((id, Role::DataSeries, meaning), f)?;
        Ok(found)
    }

    fn waterfall(&mut self, o: Fields<'a>, f: &mut Fuel) -> R<()> {
        let mut scales = self.axes.iter().map(|x| x.1);
        if !scales.by_ref().eq([AxisScale::Category, AxisScale::Linear]) {
            return Err(Error::Type);
        }
        let bars = o.items("bars")?;
        let last = bars.len().checked_sub(1).ok_or(Error::Syntax)?;
        let mut balance = BigRational::integer(0, f)?;
        let mut changes = false;
        for (at, x) in bars.enumerate() {
            let o = closed(x, &["id", "label", "kind", "value", "end"], &[], f)?;
            label(o, "label", f)?;
            let kind = o.text("kind")?;
            let placed = match kind {
                "opening" => at == 0,
                "closing" => at == last && at > 0,
                "change" | "subtotal" => 0 < at && at < last,
                _ => false,
            };
            require(placed)?;
            changes |= kind == "change";
            let [value, end] = self.mark(o, x, ["value", "end"], f)?;
            let value = &self.quantities[value].value;
            if matches!(kind, "opening" | "change") {
                balance = balance.add(value, f)?;
            } else if *value != balance {
                return Err(Error::Mismatch);
            }
            if self.quantities[end].value != balance {
                return Err(Error::Mismatch);
            }
        }
        require(changes)
    }

    fn plot(&mut self, o: Fields<'a>, bars: bool, f: &mut Fuel) -> R<()> {
        let mut series = V::new();
        for x in nonempty(o.at("points")?)? {
            let (o, across, up) = if x.get("category").is_some() {
                let required = ["id", "series", "category_axis", "category", "y"];
                let o = closed(x, &required, &[], f)?;
                label(o, "category", f)?;
                let axis = o.text("category_axis")?;
                if !bars || self.scale(axis, f)? != AxisScale::Category {
                    return Err(Error::Type);
                }
                let [y] = self.mark(o, x, ["y"], f)?;
                (o, axis, self.quantities[y].axis)
            } else if x.get("low").is_some() {
                let o = closed(x, &["id", "series", "x", "y", "low", "high"], &[], f)?;
                let keys = ["x", "y", "low", "high"];
                let [x, y, low, high] = self.mark(o, x, keys, f)?.map(|at| &self.quantities[at]);
                let below = low.value.cmp(&y.value, f)? != Ordering::Greater;
                let above = y.value.cmp(&high.value, f)? != Ordering::Greater;
                let axes = low.axis == y.axis && high.axis == y.axis;
                if !axes || !below || !above || low.value == high.value {
                    return Err(Error::Range);
                }
                (o, x.axis, y.axis)
            } else {
                let o = closed(x, &["id", "series", "x", "y"], &[], f)?;
                let [x, y] = self.mark(o, x, ["x", "y"], f)?;
                (o, self.quantities[x].axis, self.quantities[y].axis)
            };
            series.push((named(o, "series")?, across, up), f)?;
        }
        charge(series.len(), self.axes.len() + 8, f)?;
        series.sort_unstable();
        let split = |a: &(&str, &str, &str), b: &(&str, &str, &str)| a.0 == b.0 && a != b;
        if series.windows(2).any(|pair| split(&pair[0], &pair[1])) {
            return Err(Error::Mismatch);
        }
        // Each axis carries one direction of at least one series.
        for (axis, _) in self.axes.iter() {
            let across = series.iter().any(|x| x.1 == *axis);
            let up = series.iter().any(|x| x.2 == *axis);
            if across == up {
                return Err(Error::Inventory);
            }
        }
        Ok(())
    }
}

/// Check the raster comparison and return its digest.
fn check_render(diff: JsonRef<'_>, source: D, output: D, pages: u64, f: &mut Fuel) -> R<D> {
    let totals = ["total_pixels", "different_pixels", "max_channel_delta"];
    let required = [
        "schema",
        "schema_version",
        "digest_sha256",
        "profile",
        "input_sha256",
        "reference_sha256",
        "tolerance_pt",
        "dpi",
        "pages",
        totals[0],
        totals[1],
        totals[2],
    ];
    let o = closed(diff, &required, &[], f)?;
    o.tag("schema", ArtifactSchema::PageDiff.name())?;
    o.tag("schema_version", "1.0")?;
    o.tag("profile", ClaimKind::FigureCover.name())?;
    let digest = o.digest("digest_sha256")?;
    if o.digest("input_sha256")? != output
        || o.digest("reference_sha256")? != source
        || digest == output
        || digest == source
        || o.count("tolerance_pt", f)? != 0
    {
        return Err(Error::Mismatch);
    }
    if !(36..=2400).contains(&o.count("dpi", f)?) {
        return Err(Error::Range);
    }
    let rows = o.items("pages")?;
    if rows.len() as u64 != pages {
        return Err(Error::Inventory);
    }
    let mut sums = [0u64; 3];
    for (page, row) in (1..).zip(rows) {
        let row = closed(row, &["page", totals[0], totals[1], totals[2]], &[], f)?;
        let [all, different, delta] = totals.map(|key| row.count(key, f));
        let (all, different, delta) = (all?, different?, delta?);
        if row.count("page", f)? != page
            || different > all
            || all == 0
            || delta > 255
            || (different == 0) != (delta == 0)
        {
            return Err(Error::Inventory);
        }
        sums[0] = sums[0].checked_add(all).ok_or(Error::Range)?;
        sums[1] = sums[1].checked_add(different).ok_or(Error::Range)?;
        sums[2] = sums[2].max(delta);
    }
    for (key, sum) in totals.iter().zip(sums) {
        if o.count(key, f)? != sum {
            return Err(Error::Inventory);
        }
    }
    Ok(digest)
}

/// Read the source atoms in page order.
fn atoms<'a>(o: Fields<'a>, pages: u64, f: &mut Fuel) -> R<V<Atom<'a>>> {
    let mut atoms = V::new();
    for x in nonempty(o.at("inventory")?)? {
        atoms.push(Atom::read(x, f)?, f)?;
    }
    unique(atoms.iter().map(|x| (x.page, x.id)), f)?;
    if !atoms.is_sorted_by_key(|x| x.page) || atoms.iter().any(|x| x.page > pages) {
        return Err(Error::Inventory);
    }
    let assignments = o.items("assignments")?;
    if assignments.len() != atoms.len() {
        return Err(Error::Inventory);
    }
    for (atom, row) in atoms.iter().zip(assignments) {
        let o = closed(row, &["page", "atom_id", "owner_id"], &[], f)?;
        let assigned = (o.count("page", f)?, o.text("atom_id")?, o.text("owner_id")?);
        if assigned != (atom.page, atom.id, atom.owner) {
            return Err(Error::Mismatch);
        }
    }
    Ok(atoms)
}

/// Compare each atom with the object that owns it.
fn check_owners(atoms: &[Atom<'_>], owners: &[Owner<'_>], f: &mut Fuel) -> R<()> {
    charge(atoms.len(), rounds(owners.len()) + 1, f)?;
    let mut painted = V::new();
    let mut drawn = V::new();
    for x in atoms.iter().filter(|x| x.kind != AtomKind::Clip) {
        painted.push((x.owner, x.page), f)?;
        if x.kind == AtomKind::VectorPath {
            drawn.push(x.owner, f)?;
        }
    }
    painted.sort_unstable();
    drawn.sort_unstable();
    for x in atoms {
        let at = owners.binary_search_by_key(&x.owner, |owner| owner.0);
        let (_, role, meaning) = owners[at.map_err(|_| Error::Inventory)?];
        let agrees = match x.kind {
            AtomKind::Clip => {
                x.role == Role::ClipBoundary && painted.binary_search(&(x.owner, x.page)).is_ok()
            }
            AtomKind::RasterImage => return Err(Error::Evidence),
            AtomKind::GlyphRun | AtomKind::VectorPath => x.role == role,
        };
        if !agrees || x.meaning != meaning {
            return Err(Error::Mismatch);
        }
    }
    for (id, role, _) in owners {
        let at = painted.partition_point(|x| x.0 < *id);
        if painted.get(at).map(|x| x.0) != Some(*id) {
            return Err(Error::Inventory);
        }
        if role.data() && drawn.binary_search(id).is_err() {
            return Err(Error::Evidence);
        }
    }
    Ok(())
}

/// Replay a figure report and write the only certificate that it supports.
pub(crate) fn envelope(root: JsonRef<'_>, f: &mut Fuel) -> R<Buf> {
    let required = [
        "schema",
        "schema_version",
        "revision_id",
        "generation",
        "source",
        "page_count",
        "task",
        "decision",
        "reason",
        "inventory",
        "assignments",
        "exact_cover",
        "semantic_meaning",
        "structural_resolutions",
        "model",
        "output",
        "page_diff",
        "source_analysis",
    ];
    let o = closed(root, &required, &["certificate"], f)?;
    o.tag("schema", ArtifactSchema::Recovered.name())?;
    o.tag("schema_version", "1.0")?;
    let analysis = o.at("source_analysis")?;
    let analysis = closed(analysis, &["segmentation_version"], &["fingerprint"], f)?;
    require(!analysis.text("segmentation_version")?.is_empty())?;
    analysis.find("fingerprint").map(digest).transpose()?;
    let revision_id = named(o, "revision_id")?;
    // A refusal and a decompiled document carry no figure claim.
    if o.text("task")? != "refigure"
        || (o.text("decision")?, o.text("reason")?) != ("recovered", "none")
        || o.items("structural_resolutions")?.len() != 0
    {
        return Err(Error::Evidence);
    }
    let (source, output) = (
        Blob::read(o.at("source")?, f)?,
        Blob::read(o.at("output")?, f)?,
    );
    if source.digest == output.digest {
        return Err(Error::Evidence);
    }
    let pages = ordinal(o, "page_count", f)?;
    let page_diff = check_render(o.at("page_diff")?, source.digest, output.digest, pages, f)?;
    let atoms = atoms(o, pages, f)?;
    let figure = Figure::read(o.at("model")?, source.digest, f)?;
    check_owners(&atoms, &figure.owners, f)?;

    let total = atoms.len() as u64;
    let exact = Tally {
        unit: CoverageUnit::Atom,
        source: "independent.atoms",
        population: hash(&o.at("inventory")?, f)?,
        covered: total,
        total,
    };
    exact.matches(o.at("exact_cover")?, f)?;
    let data = || atoms.iter().filter(|x| x.role.data());
    let rows = listed(|| {
        data().map(|x| {
            each(move |w| {
                w.item(&x.page)?;
                w.item(x.id)?;
                w.item(x.owner)?;
                w.item(&x.role)?;
                w.item(&x.meaning)
            })
        })
    });
    let total = data().count() as u64;
    if total == 0 {
        return Err(Error::Evidence);
    }
    let meaning = Tally {
        source: "independent.meaning",
        population: hash(&rows, f)?,
        covered: total,
        total,
        ..exact
    };
    meaning.matches(o.at("semantic_meaning")?, f)?;

    let body = Blob::of(&Without(root, Some("certificate")), f)?;
    let revision = RevisionBinding {
        revision_id,
        source_tree: source.digest,
        generation: Some(o.count("generation", f)?),
    };
    let mut inputs = V::new();
    inputs.push(source.artifact("source", revision_id), f)?;
    inputs.push(body.artifact("report", ArtifactSchema::Recovered.name()), f)?;
    cover(&atoms, exact, page_diff, inputs, output, revision, f)
}

/// Write the certificate with one covered entry for each atom.
fn cover<'a>(
    atoms: &[Atom<'a>],
    exact: Tally<'a>,
    page_diff: D,
    inputs: V<crate::wire::Artifact<'a>>,
    output: Blob,
    revision: RevisionBinding<'a>,
    f: &mut Fuel,
) -> R<Buf> {
    let mut names = V::new();
    for x in atoms {
        let page = json::canonical(&Decimals(x.page.into()), f)?;
        let mut name = Buf::new();
        name.push(b'p', f)?;
        name.extend_from_slice(&page[1..page.len() - 1], f)?;
        name.push(b'/', f)?;
        name.extend_from_slice(x.id.as_bytes(), f)?;
        names.push(name, f)?;
    }
    let mut entries = V::new();
    for (name, x) in names.iter().zip(atoms) {
        let entry = Entry {
            item_id: utf8(name)?,
            disposition: Disposition::Covered,
            owner_or_reason: x.owner,
        };
        entries.push(entry, f)?;
    }
    let claim = ClaimKind::FigureCover;
    let body = inputs.last().ok_or(Error::Evidence)?.digest;
    let id = CertificateName::new(&(claim, body), f)?;
    let policy = replay_profile(claim.name(), f)?;
    let certificate = Certificate {
        version: Version::V1_0,
        certificate_id: id.text()?,
        claim,
        inputs,
        output: output.artifact("result", claim.name()),
        policy: PolicyBinding::named(utf8(&policy)?, f)?,
        revision,
        checker_version: CHECKER,
        producer: "weavon-refigure",
        coverage: exact.coverage(),
        evidence: Evidence::Ledger(Ledger {
            digest: hash(&*entries, f)?,
            page_diff: Some(page_diff),
            item_kind: ItemKind::PageAtom,
            total: exact.total,
            explained: exact.total,
            residual: 0,
            complete: true,
            entries,
        }),
    };
    certificate.encode(f)
}

/// What a fresh read of the source and the released figure must repeat.
pub(crate) const FACTS: [&str; 8] = [
    "generation",
    "inventory",
    "model",
    "output",
    "page_diff",
    "revision_id",
    "source",
    "source_analysis",
];
