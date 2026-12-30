//! RFC 12 release evidence, with a page count for each side of the page diff.

use crate::{
    Buf, D, Error, R, V,
    coverage::{Blob, Pins, Tally},
    envelope::{Envelope, fresh, listed},
    grammar::{item_id, require, rounds, unique},
    json::{self, Fields, Without, canonical, closed, each, hash, is_null, items},
    recovered::{AtomKind, Role, atom_id, ordinal},
    request::{Operation, Request},
    text::printable,
    wire::{ArtifactSchema, ClaimKind, CoverageUnit, PolicyBinding, RevisionBinding, names},
};
use core::cmp::Ordering;
use weavon_base::{Fuel, json::JsonRef};

names! {
    PartKind {
        Script = "script",
        Macro = "macro",
        ExternalLink = "external_link",
        TrackingPixel = "tracking_pixel",
        EmbeddedFile = "embedded_file",
        HiddenLayer = "hidden_layer",
        Metadata = "metadata",
        Xfa = "xfa",
        LaunchAction = "launch_action",
        OleObject = "ole_object",
        DdeField = "dde_field",
        RemoteTemplate = "remote_template",
        FormSubmit = "form_submit",
        RichMedia = "rich_media",
        FontProgram = "font_program",
        TrailingData = "trailing_data",
        Other = "other_active",
    }
    Format {
        Pdf = "pdf",
        Docx = "docx",
        Xlsx = "xlsx",
        Pptx = "pptx",
        Image = "image",
        Font = "font",
    }
    Termination {
        Complete = "complete",
        FuelExhausted = "fuel_exhausted",
        MemoryExhausted = "memory_exhausted",
        Timeout = "timeout",
        ReaderError = "reader_error",
    }
}

/// A page and the atom on it.
type Key<'a> = (u64, &'a str);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Removed,
    Refused,
    Rewritten { replacement: D },
}

struct Part<'a> {
    raw: JsonRef<'a>,
    atoms: V<Key<'a>>,
    action: Action,
}

fn key<'a>(o: Fields<'a>, f: &mut Fuel) -> R<Key<'a>> {
    let id = o.text("atom_id")?;
    require(atom_id(id))?;
    Ok((ordinal(o, "page", f)?, id))
}

/// Read a closed list of atom keys in order.
fn keys<'a>(node: JsonRef<'a>, f: &mut Fuel) -> R<V<Key<'a>>> {
    let mut keys = V::new();
    for x in items(node)? {
        keys.push(key(closed(x, &["page", "atom_id"], &[], f)?, f)?, f)?;
    }
    require(keys.is_sorted_by(|a, b| a < b))?;
    Ok(keys)
}

fn same(a: JsonRef<'_>, b: JsonRef<'_>, f: &mut Fuel) -> R<bool> {
    Ok(hash(&a, f)? == hash(&b, f)?)
}

/// Read one active part as `(kind, id, location, atoms)`.
fn active<'a>(raw: JsonRef<'a>, f: &mut Fuel) -> R<(PartKind, &'a str, &'a str, V<Key<'a>>)> {
    let required = ["id", "kind", "location", "covered_atoms"];
    let x = closed(raw, &required, &["reason"], f)?;
    let kind = PartKind::read(x.at("kind")?)?;
    let (id, location) = (x.text("id")?, x.text("location")?);
    require(item_id(id) && item_id(location))?;
    match (kind, x.find("reason")) {
        (PartKind::Other, Some(reason)) => {
            let reason = json::text(reason)?;
            require(!reason.contains(['\r', '\n']) && printable(reason, f)?)?;
        }
        (PartKind::Other, None) | (_, Some(_)) => return Err(Error::Syntax),
        _ => {}
    }
    let atoms = keys(x.at("covered_atoms")?, f)?;
    if let Some(place) = location.strip_prefix("page/") {
        f.step(atoms.len())?;
        let names = |&(page, atom): &Key<'_>| {
            let page = |p: &str| !p.starts_with(['0', '+']) && p.parse() == Ok(page);
            place
                .split_once('/')
                .is_some_and(|(p, a)| page(p) && a == atom)
        };
        if !atoms.iter().any(names) {
            return Err(Error::Inventory);
        }
    }
    Ok((kind, id, location, atoms))
}

/// Read each active part with its disposition.
fn parts<'a>(o: Fields<'a>, f: &mut Fuel) -> R<V<Part<'a>>> {
    let inventory = o.items("active_inventory")?;
    let actions = o.items("dispositions")?;
    if inventory.len() != actions.len() {
        return Err(Error::Inventory);
    }
    let mut parts = V::new();
    let mut ids = V::new();
    let mut places = V::new();
    for (raw, action) in inventory.zip(actions) {
        let (kind, id, location, atoms) = active(raw, f)?;
        let text = json::text(action.get("action").ok_or(Error::Syntax)?)?;
        let common = ["id", "action", "covered_atoms", "replacement_sha256"];
        let given = if text == "rewritten" { 4 } else { 3 };
        let y = closed(action, &common[..given], &[], f)?;
        let action = match text {
            "removed" => Action::Removed,
            "refused" => Action::Refused,
            "rewritten" => Action::Rewritten {
                replacement: y.digest("replacement_sha256")?,
            },
            _ => return Err(Error::Syntax),
        };
        if y.text("id")? != id || *keys(y.at("covered_atoms")?, f)? != *atoms {
            return Err(Error::Inventory);
        }
        let hidden = matches!(
            kind,
            PartKind::ExternalLink | PartKind::HiddenLayer | PartKind::TrackingPixel
        );
        match action {
            Action::Removed if !atoms.is_empty() => return Err(Error::Evidence),
            Action::Rewritten { .. } if !hidden => return Err(Error::Evidence),
            _ => {}
        }
        ids.push(id, f)?;
        places.push(location, f)?;
        parts.push(Part { raw, atoms, action }, f)?;
    }
    require(ids.is_sorted_by(|a, b| a < b))?;
    unique(places.iter(), f)?;
    Ok(parts)
}

struct Atom<'a> {
    key: Key<'a>,
    digest: D,
    raw: JsonRef<'a>,
}

/// Rows of one side in page order, with an index in key order.
struct Side<'a> {
    rows: V<Atom<'a>>,
    order: V<(Key<'a>, usize)>,
}

impl<'a> Side<'a> {
    fn read(node: JsonRef<'a>, pages: u64, f: &mut Fuel) -> R<Self> {
        let mut rows = V::new();
        for raw in items(node)? {
            let required = [
                "page",
                "atom_id",
                "kind",
                "owner_id",
                "role",
                "paint_sha256",
                "semantics",
            ];
            let o = closed(raw, &required, &[], f)?;
            AtomKind::read(o.at("kind")?)?;
            Role::read(o.at("role")?)?;
            o.digest("paint_sha256")?;
            require(item_id(o.text("owner_id")?) && !o.text("semantics")?.is_empty())?;
            let row = Atom {
                key: key(o, f)?,
                digest: hash(&raw, f)?,
                raw,
            };
            rows.push(row, f)?;
        }
        if !rows.is_sorted_by_key(|x| x.key.0) || rows.last().is_some_and(|x| x.key.0 > pages) {
            return Err(Error::Inventory);
        }
        let order = unique(rows.iter().enumerate().map(|(at, x)| (x.key, at)), f)?;
        require(order.windows(2).all(|pair| pair[0].0 != pair[1].0))?;
        Ok(Self { rows, order })
    }

    fn find(&self, key: Key<'_>, f: &mut Fuel) -> R<Option<&Atom<'a>>> {
        f.step(rounds(self.order.len()))?;
        let at = self.order.binary_search_by(|x| x.0.cmp(&key));
        Ok(at.ok().map(|at| &self.rows[self.order[at].1]))
    }

    /// Require one count for each page. A page without atoms needs an explicit zero.
    fn check_counts(&self, counts: json::Items<'_>, pages: u64, f: &mut Fuel) -> R<()> {
        if counts.len() as u64 != pages {
            return Err(Error::Inventory);
        }
        let mut rows = self.rows.iter().peekable();
        for (page, count) in (1..).zip(counts) {
            let mut found = 0;
            while rows.next_if(|x| x.key.0 == page).is_some() {
                f.step(1)?;
                found += 1;
            }
            if json::count(count, f)? != found {
                return Err(Error::Inventory);
            }
        }
        Ok(())
    }
}

/// What the preservation ledger proves about one released file.
struct Preservation<'a> {
    inventory: Tally<'a>,
    preserved: bool,
}

impl<'a> Preservation<'a> {
    fn read(
        node: JsonRef<'a>,
        source: D,
        candidate: D,
        parts: &[Part<'_>],
        f: &mut Fuel,
    ) -> R<Self> {
        let required = [
            "page_diff",
            "original",
            "reconstructed",
            "tiles",
            "coverage",
        ];
        let o = closed(node, &required, &[], f)?;
        let required = [
            "schema",
            "schema_version",
            "profile",
            "digest_sha256",
            "input_sha256",
            "reference_sha256",
            "input_pages",
            "reference_pages",
            "tolerance_pt",
            "input_atom_counts",
            "reference_atom_counts",
        ];
        let diff = closed(o.at("page_diff")?, &required, &[], f)?;
        diff.tag("schema", ArtifactSchema::PageDiff.name())?;
        diff.tag("schema_version", "1.0")?;
        diff.tag("profile", "disarm_preservation")?;
        let digest = diff.digest("digest_sha256")?;
        if diff.digest("input_sha256")? != candidate
            || diff.digest("reference_sha256")? != source
            || digest == candidate
            || digest == source
            || diff.count("tolerance_pt", f)? != 0
        {
            return Err(Error::Mismatch);
        }
        let old_pages = ordinal(diff, "reference_pages", f)?;
        let new_pages = ordinal(diff, "input_pages", f)?;
        let old = Side::read(o.at("original")?, old_pages, f)?;
        let new = Side::read(o.at("reconstructed")?, new_pages, f)?;
        old.check_counts(diff.items("reference_atom_counts")?, old_pages, f)?;
        new.check_counts(diff.items("input_atom_counts")?, new_pages, f)?;
        let covered = check_tiles(&old, &new, o.items("tiles")?, f)?;
        for part in parts {
            check_part(part, &old, &new, candidate, f)?;
        }
        let inventory = Tally {
            unit: CoverageUnit::Atom,
            source: "independent.original",
            population: hash(&o.at("original")?, f)?,
            covered,
            total: old.rows.len() as u64,
        };
        inventory.matches(o.at("coverage")?, f)?;
        let rows = |side: &Side<'_>| side.rows.len();
        let mut pairs = old.rows.iter().zip(new.rows.iter());
        let equal = rows(&old) == rows(&new) && pairs.all(|(a, b)| a.digest == b.digest);
        Ok(Self {
            inventory,
            preserved: equal && old_pages == new_pages,
        })
    }
}

/// Replay the comparison of each atom and count the equal ones.
fn check_tiles(old: &Side<'_>, new: &Side<'_>, mut tiles: json::Items<'_>, f: &mut Fuel) -> R<u64> {
    let (mut before, mut after) = (old.order.iter().peekable(), new.order.iter().peekable());
    let mut equal = 0;
    loop {
        let sides = (before.peek(), after.peek());
        let order = match sides {
            (None, None) => break,
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (Some(a), Some(b)) => a.0.cmp(&b.0),
        };
        let a = before.next_if(|_| order != Ordering::Greater);
        let b = after.next_if(|_| order != Ordering::Less);
        let (key, kind) = match (a, b) {
            (Some(a), Some(b)) if old.rows[a.1].digest == new.rows[b.1].digest => (a.0, "same"),
            (Some(a), Some(_)) => (a.0, "changed"),
            (Some(a), None) => (a.0, "reference_only"),
            (None, Some(b)) => (b.0, "input_only"),
            (None, None) => break,
        };
        let tile = tiles.next().ok_or(Error::Inventory)?;
        let tile = closed(tile, &["page", "atom_id", "kind"], &[], f)?;
        if (tile.count("page", f)?, tile.text("atom_id")?) != key || tile.text("kind")? != kind {
            return Err(Error::Mismatch);
        }
        equal += u64::from(kind == "same");
    }
    if tiles.next().is_some() {
        return Err(Error::Inventory);
    }
    Ok(equal)
}

/// Require that a rewrite kept each visible atom of its part.
fn check_part(
    part: &Part<'_>,
    old: &Side<'_>,
    new: &Side<'_>,
    candidate: D,
    f: &mut Fuel,
) -> R<()> {
    let mut kept = V::new();
    for &key in part.atoms.iter() {
        let before = old.find(key, f)?.ok_or(Error::Inventory)?;
        if let Action::Rewritten { .. } = part.action {
            let after = new.find(key, f)?.ok_or(Error::Evidence)?;
            if after.digest != before.digest {
                return Err(Error::Evidence);
            }
            kept.push(after.raw, f)?;
        }
    }
    if let Action::Rewritten { replacement } = part.action {
        let rows = listed(|| kept.iter());
        if replacement != hash(&(candidate, part.raw, rows), f)? {
            return Err(Error::Mismatch);
        }
    }
    Ok(())
}

fn check_budget(node: JsonRef<'_>, end: Termination, f: &mut Fuel) -> R<()> {
    let keys = [
        "fuel_limit",
        "fuel_reserved",
        "fuel_denied",
        "memory_limit_bytes",
        "peak_bytes",
        "live_bytes",
        "allocation_denied_bytes",
        "timeout_ms",
        "elapsed_ms",
    ];
    let o = closed(node, &keys, &[], f)?;
    let mut n = [0; 9];
    for (n, key) in n.iter_mut().zip(keys) {
        *n = o.count(key, f)?;
    }
    let [
        fuel,
        used,
        denied,
        memory,
        peak,
        live,
        refused,
        timeout,
        elapsed,
    ] = n;
    let fits = used <= fuel && live <= peak && peak <= memory;
    let real =
        fits && (denied == 0 || denied > fuel - used) && (refused == 0 || refused > memory - live);
    let ended = (end == Termination::FuelExhausted) == (denied > 0)
        && (end == Termination::MemoryExhausted) == (refused > 0)
        && (end == Termination::Timeout) == (elapsed >= timeout);
    let charged = end != Termination::Complete || used > 0 && peak > 0;
    if fuel > 0 && memory > 0 && timeout > 0 && real && ended && charged {
        Ok(())
    } else {
        Err(Error::Inventory)
    }
}

/// Check the pinned build and return the grammar digest and the policy.
fn check_build<'a>(o: Fields<'a>, f: &mut Fuel) -> R<(D, &'a str)> {
    let required = ["format", "grammar", "policy", "grammar_sha256"];
    let profile = closed(o.at("profile")?, &required, &[], f)?;
    let format = Format::read(profile.at("format")?)?.name();
    let (grammar, policy) = (profile.text("grammar")?, profile.text("policy")?);
    let inner = |s: &str, head: &str, tail: &str| {
        s.strip_prefix(head).and_then(|s| s.strip_suffix(tail)) == Some(format)
    };
    require(inner(grammar, "safe.", ".v1") && inner(policy, "disarm.", ".strict"))?;
    let proofs = [
        "proof_binary_sha256",
        "safe_bytes_verus_sha256",
        "preservation_verus_sha256",
        "fuel_kani_sha256",
    ];
    let required = [proofs[0], proofs[1], proofs[2], proofs[3], "acceptor_loc"];
    let build = closed(o.at("build")?, &required, &[], f)?;
    let mut digests = V::new();
    for key in proofs {
        digests.push(build.digest(key)?, f)?;
    }
    unique(digests.iter(), f)?;
    if !(1..=3500).contains(&build.count("acceptor_loc", f)?) {
        return Err(Error::Range);
    }
    Ok((profile.digest("grammar_sha256")?, policy))
}

struct Isolation {
    reader: u64,
    checker: u64,
}

impl Isolation {
    fn read(node: JsonRef<'_>, f: &mut Fuel) -> R<Self> {
        let required = [
            "parent_pid",
            "reader_pid",
            "checker_pid",
            "reader_access",
            "transport",
            "publisher",
            "sandbox_sha256",
        ];
        let o = closed(node, &required, &[], f)?;
        o.tag("reader_access", "input_only")?;
        o.tag("transport", "bounded_pipe")?;
        o.tag("publisher", "release_checker")?;
        o.digest("sandbox_sha256")?;
        let (parent, reader) = (ordinal(o, "parent_pid", f)?, ordinal(o, "reader_pid", f)?);
        let checker = ordinal(o, "checker_pid", f)?;
        if parent == reader || parent == checker || reader == checker {
            return Err(Error::Evidence);
        }
        Ok(Self { reader, checker })
    }
}

/// The scan of the released bytes. `false` means that the grammar rejected them.
fn check_scan(
    node: JsonRef<'_>,
    checker: u64,
    grammar: D,
    candidate: Blob,
    f: &mut Fuel,
) -> R<bool> {
    let required = [
        "checker_pid",
        "candidate_sha256",
        "grammar_sha256",
        "consumed_bytes",
        "rejection_offset",
    ];
    let o = closed(node, &required, &[], f)?;
    if o.count("checker_pid", f)? != checker
        || o.digest("candidate_sha256")? != candidate.digest
        || o.digest("grammar_sha256")? != grammar
    {
        return Err(Error::Mismatch);
    }
    let consumed = o.count("consumed_bytes", f)?;
    let rejection = o.at("rejection_offset")?;
    let accepted = is_null(rejection);
    let complete = if accepted {
        consumed == candidate.size
    } else {
        consumed <= candidate.size && json::count(rejection, f)? == consumed
    };
    if complete {
        Ok(accepted)
    } else {
        Err(Error::Inventory)
    }
}

/// Replay a report and write each certificate that it supports.
pub(crate) fn seal(root: JsonRef<'_>, f: &mut Fuel) -> R<V<Buf>> {
    let required = [
        "schema",
        "schema_version",
        "revision_id",
        "generation",
        "profile",
        "build",
        "input",
        "isolation",
        "budget",
        "transcript",
        "active_inventory",
        "dispositions",
        "safe_bytes",
        "preservation",
        "decision",
        "reason",
    ];
    let o = closed(root, &required, &["output", "certificates"], f)?;
    o.tag("schema", ArtifactSchema::DisarmReport.name())?;
    o.tag("schema_version", "1.0")?;
    let revision_id = o.text("revision_id")?;
    require(item_id(revision_id))?;
    let generation = o.count("generation", f)?;
    let (grammar, policy) = check_build(o, f)?;
    let input = Blob::read(o.at("input")?, f)?;
    let isolation = Isolation::read(o.at("isolation")?, f)?;
    let required = [
        "reader_pid",
        "input_sha256",
        "termination",
        "active_parts",
        "candidate",
    ];
    let transcript = closed(o.at("transcript")?, &required, &[], f)?;
    if transcript.count("reader_pid", f)? != isolation.reader
        || transcript.digest("input_sha256")? != input.digest
    {
        return Err(Error::Mismatch);
    }
    let end = Termination::read(transcript.at("termination")?)?;
    check_budget(o.at("budget")?, end, f)?;
    let parts = parts(o, f)?;
    let seen = transcript.at("active_parts")?;
    if end == Termination::ReaderError {
        items(seen)?.try_for_each(|x| active(x, f).map(|_| ()))?;
    } else if !same(seen, o.at("active_inventory")?, f)? {
        return Err(Error::Inventory);
    }
    let refused = |x: &Part<'_>| x.action == Action::Refused;
    let release = end == Termination::Complete && !parts.iter().any(refused);
    let candidate = transcript.at("candidate")?;
    let (scan, preservation) = (o.at("safe_bytes")?, o.at("preservation")?);
    if is_null(candidate) {
        // Nothing was released, so no certificate can exist.
        let empty = is_null(scan) && is_null(preservation) && parts.iter().all(refused);
        if release || !empty {
            return Err(Error::Evidence);
        }
        let reason = match end {
            Termination::Complete => "active_refused",
            end => end.name(),
        };
        return finish(o, reason, None, V::new(), f);
    }
    let candidate = Blob::read(candidate, f)?;
    let identical = candidate.digest == input.digest;
    if !release || identical && (candidate != input || !parts.is_empty()) {
        return Err(Error::Evidence);
    }
    for part in parts.iter() {
        if part.action
            == (Action::Rewritten {
                replacement: input.digest,
            })
        {
            return Err(Error::Evidence);
        }
    }
    if !check_scan(scan, isolation.checker, grammar, candidate, f)? {
        for part in parts.iter() {
            if let Action::Rewritten { replacement } = part.action {
                let binding = each(|w| {
                    w.item(&candidate.digest)?;
                    w.item(&part.raw)?;
                    w.null()
                });
                if replacement != hash(&binding, f)? {
                    return Err(Error::Mismatch);
                }
            }
        }
        if !is_null(preservation) {
            return Err(Error::Evidence);
        }
        return finish(o, "unsafe_bytes", None, V::new(), f);
    }
    let kept = Preservation::read(preservation, input.digest, candidate.digest, &parts, f)?;
    let reason = match kept {
        Preservation {
            preserved: false, ..
        } if identical => return Err(Error::Mismatch),
        Preservation {
            preserved: false, ..
        } => "content_changed",
        Preservation { inventory, .. } if inventory.total == 0 => "empty_population",
        _ => "none",
    };
    let bytes = Tally {
        unit: CoverageUnit::Byte,
        source: "independent.candidate",
        population: candidate.digest,
        covered: candidate.size,
        total: candidate.size,
    };
    let safe = Envelope {
        claim: ClaimKind::SafeOutput,
        schema: ArtifactSchema::DisarmReport,
        producer: "weavon-disarm",
        policy,
        revision_id,
        generation,
        source: input,
        result: candidate,
        report: Blob::of(&Without(root, Some("certificates")), f)?,
        inventory: bytes,
    };
    let mut certificates = V::new();
    certificates.push(safe.encode(f)?, f)?;
    if reason == "none" {
        let kept = Envelope {
            claim: ClaimKind::ContentPreserved,
            inventory: kept.inventory,
            ..safe
        };
        certificates.push(kept.encode(f)?, f)?;
    }
    finish(o, reason, Some(candidate), certificates, f)
}

/// Compare the release decision with the replayed one.
fn finish(
    o: Fields<'_>,
    reason: &str,
    candidate: Option<Blob>,
    certificates: V<Buf>,
    f: &mut Fuel,
) -> R<V<Buf>> {
    let decision = if reason == "none" {
        "released"
    } else {
        "refused"
    };
    let released = candidate.filter(|_| reason == "none");
    let output = match o.find("output") {
        Some(node) => Some(Blob::read(node, f)?),
        None => None,
    };
    if o.text("reason")? != reason || o.text("decision")? != decision || output != released {
        return Err(Error::Mismatch);
    }
    Ok(certificates)
}

/// Replay a report body and write each certificate that it supports.
///
/// A released file has two. A file that is safe but changed has one. A refusal
/// without a safe file has none.
pub fn certificates(body: &[u8], f: &mut Fuel) -> R<V<Buf>> {
    seal(json::parse(body, f)?.root(), f)
}

/// Replay a complete report, compare its certificates and read its files again.
pub fn verify(report: &[u8], pins: &mut dyn Pins, f: &mut Fuel) -> R<()> {
    let doc = json::parse(report, f)?;
    let root = doc.root();
    let expected = seal(root, f)?;
    let received = items(root.get("certificates").ok_or(Error::Evidence)?)?;
    if received.len() != expected.len() {
        return Err(Error::Mismatch);
    }
    for (received, expected) in received.zip(expected.iter()) {
        if *canonical(&received, f)? != **expected {
            return Err(Error::Mismatch);
        }
    }
    observe(root, pins, f)
}

/// The manifest of the one question behind a report. The host answers it.
///
/// Both claims of a released file share it, and a refusal has it too. See
/// [`crate::coverage::request`] for each other claim.
pub fn request(report: &[u8], f: &mut Fuel) -> R<Buf> {
    let doc = json::parse(report, f)?;
    canonical(&question(doc.root(), f)?, f)
}

fn question<'a>(root: JsonRef<'a>, f: &mut Fuel) -> R<Request<'a>> {
    let o = json::open(root)?;
    let revision_id = o.text("revision_id")?;
    let input = Blob::read(o.at("input")?, f)?;
    let candidate = json::open(o.at("transcript")?)?.at("candidate")?;
    let output = if is_null(candidate) {
        None
    } else {
        Some(Blob::read(candidate, f)?.artifact("result", "candidate"))
    };
    let mut profile = Buf::new();
    profile.extend_from_slice(b"replay.disarm_report", f)?;
    let mut inputs = V::new();
    inputs.push(input.artifact("source", revision_id), f)?;
    Ok(Request {
        operation: Operation::Report,
        profile,
        claim: None,
        policy: PolicyBinding::named(json::open(o.at("profile")?)?.text("policy")?, f)?,
        revision: RevisionBinding {
            revision_id,
            source_tree: input.digest,
            generation: Some(o.count("generation", f)?),
        },
        inputs,
        output,
        population: None,
    })
}

/// Compare the report with a fresh read of the input and the candidate.
pub(crate) fn observe(root: JsonRef<'_>, pins: &mut dyn Pins, f: &mut Fuel) -> R<()> {
    let facts = [
        "active_inventory",
        "budget",
        "build",
        "generation",
        "input",
        "isolation",
        "preservation",
        "profile",
        "revision_id",
        "safe_bytes",
        "transcript",
    ];
    fresh(&question(root, f)?, root, &facts, pins, f)
}
