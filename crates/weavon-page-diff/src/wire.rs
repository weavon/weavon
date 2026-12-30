use core::cmp::Ordering;
use core::fmt::Write as _;
use weavon_base::json::{JsonKind, JsonRef, JsonValue};
use weavon_base::{BoundedBuf, BoundedVec, Fuel};

use crate::cover::{
    AssignedOwnerRef, validate_document_invariants, validate_owner_inventory, validate_page_cover,
};
use crate::diff::{charge_sort_steps, checked_add_u64, validate_atom_stream};
use crate::error::{Error, Result, escape_control_chars};
use crate::exact_dec::{AtomExactDec, ExactDec, PairedAtomCheck, verify_paired_atom_exact};
use crate::ids::{
    AtomId, Bbox, Matrix2D, OwnerId, Point2D, RuleId, Sha256Hex, SingleLineIdentifier, TolerancePt,
    normalize_zero,
};

use crate::model::{
    AtomCoverAssignment, AtomKind, ClipRule, CoordOrigin, DataRoleCounts, DiffProfile, DocumentPin,
    ExactCoverPartition, LedgerEntry, OwnerInventory, OwnerInventoryEntry, PageAtom, PageDiff,
    PageDiffDocument, PageRasterMetrics, PageSummary, PathPaintOp, RasterColorSpace, RedrawMetrics,
    ResidualReason, SCHEMA_NAME, SCHEMA_VERSION, SemanticRole, SemanticScores, VectorColorSpace,
};

const FORBIDDEN_KEYS: &[&str] = &[
    "verdict",
    "passed",
    "valid",
    "status",
    "combined_score",
    "overall_score",
];

/// Serialize a [`PageDiffDocument`] to deterministic RFC 6 JSON under `Fuel`.
///
/// Checks the ledger, shifts, cover assignments, inventory and aggregate
/// metrics against the page atoms before writing.
pub fn to_json(doc: &PageDiffDocument, fuel: &mut Fuel) -> Result<String> {
    validate_document_invariants(doc, fuel)?;
    let mut out = BoundedBuf::new();
    write_document(doc, &mut out, fuel)?;
    String::from_utf8(out.into_vec()).map_err(|_| Error::SchemaViolation {
        path: "$".to_string(),
        detail: "serialized JSON contained invalid UTF-8".to_string(),
    })
}

/// Parse an RFC 6 document and verify its fields and semantic constraints under `Fuel`.
///
/// The schema accepts integer forms such as `1.0` and `1e2`. The Rust model
/// requires counts to fit `u64`. Use [validate_json] for wire-only validation.
/// Strictly positive dimensions below binary64 range use the least positive
/// subnormal after decimal validation.
pub fn from_json_verified(input: &[u8], fuel: &mut Fuel) -> Result<PageDiffDocument> {
    let parsed = JsonValue::parse_bytes(input, fuel)?;
    scan_forbidden_and_non_finite(parsed.root(), None, fuel)?;
    parse_verified(parsed.root(), &Ordinals::default(), fuel)
}

/// Validate RFC 6 wire bytes without returning a typed document.
/// Page numbers and atom metadata counts can exceed `u64` on the wire.
pub fn validate_json(input: &[u8], fuel: &mut Fuel) -> Result<()> {
    let parsed = JsonValue::parse_bytes(input, fuel)?;
    let mut ordinals = Ordinals::default();
    scan_forbidden_and_non_finite(parsed.root(), Some(&mut ordinals), fuel)?;
    charge_sort_steps(ordinals.0.len(), fuel)?;
    weavon_base::sort::sort_unstable_by(&mut ordinals.0, ExactDec::cmp_exact);
    parse_verified(parsed.root(), &ordinals, fuel).map(drop)
}

#[derive(Default)]
struct Ordinals(BoundedVec<ExactDec>);

impl Ordinals {
    const START: u64 = 1 << 63;

    fn parse(&self, node: JsonRef<'_>, path: &str) -> Result<u64> {
        if !self.0.is_empty()
            && let JsonKind::Number(raw) = node.kind()
        {
            let d = ExactDec::parse_json_token(raw, path)?;
            if let Ok(i) = self.0.binary_search_by(|v| v.cmp_exact(&d)) {
                return Ok(Self::START + i as u64);
            }
        }
        parse_u64(node, path)
    }
}

fn parse_verified(
    root: JsonRef<'_>,
    ordinals: &Ordinals,
    fuel: &mut Fuel,
) -> Result<PageDiffDocument> {
    let Header {
        profile,
        input_pin,
        reference_pin,
        tol_dec,
        tolerance_pt,
        coord_origin,
        page_subset,
        owner_inventory,
    } = parse_header(root, ordinals, fuel)?;
    let pages_node = require_field(root, "pages", "$.pages")?;
    let JsonKind::Array(page_count_len) = pages_node.kind() else {
        return Err(Error::SchemaViolation {
            path: "$.pages".to_string(),
            detail: "expected array".to_string(),
        });
    };
    if page_count_len == 0 {
        return Err(Error::SchemaViolation {
            path: "$.pages".to_string(),
            detail: "pages must contain at least 1 item".to_string(),
        });
    }

    let max_pages = input_pin.page_count.max(reference_pin.page_count);
    let mut prev_page = 0u64;
    let mut page_numbers: BoundedVec<u64> = BoundedVec::new();
    page_numbers.try_reserve_exact(page_count_len, fuel)?;
    let mut pages: BoundedVec<PageDiff> = BoundedVec::new();
    pages.try_reserve_exact(page_count_len, fuel)?;

    let mut tot_in = 0u64;
    let mut tot_ref = 0u64;
    let mut tot_same = 0u64;
    let mut tot_moved = 0u64;
    let mut tot_in_only = 0u64;
    let mut tot_ref_only = 0u64;
    let mut global_max_shift = 0.0f64;

    let mut tot_exp_in = 0u64;
    let mut tot_res_in = 0u64;
    let mut tot_exp_ref = 0u64;
    let mut tot_res_ref = 0u64;
    let mut actual_data_explained = 0u64;
    let mut all_assigned_owners: BoundedVec<AssignedOwnerRef> = BoundedVec::new();
    let mut page_rasters: BoundedVec<PageRasterMetrics> = BoundedVec::new();

    for p_idx in 0..page_count_len {
        let Some(page_node) = pages_node.element(p_idx) else {
            return Err(Error::SchemaViolation {
                path: format!("$.pages[{p_idx}]"),
                detail: "missing page element".to_string(),
            });
        };
        let pp = format!("$.pages[{p_idx}]");
        let page_ctx = PageParseContext {
            ordinals,
            input_pin: &input_pin,
            reference_pin: &reference_pin,
            max_pages,
            prev_page,
            tolerance_pt,
            tol_dec: &tol_dec,
        };
        let parsed_page = parse_and_verify_page(page_node, &pp, &page_ctx, fuel)?;
        prev_page = parsed_page.page.page;
        page_numbers.push(parsed_page.page.page, fuel)?;

        tot_in = checked_add_u64(tot_in, parsed_page.page.summary.input_atom_count)?;
        tot_ref = checked_add_u64(tot_ref, parsed_page.page.summary.reference_atom_count)?;
        tot_same = checked_add_u64(tot_same, parsed_page.page.summary.same_count)?;
        tot_moved = checked_add_u64(tot_moved, parsed_page.page.summary.moved_count)?;
        tot_in_only = checked_add_u64(tot_in_only, parsed_page.page.summary.input_only_count)?;
        tot_ref_only =
            checked_add_u64(tot_ref_only, parsed_page.page.summary.reference_only_count)?;
        if parsed_page.page_max_shift > global_max_shift {
            global_max_shift = parsed_page.page_max_shift;
        }

        tot_exp_in = checked_add_u64(tot_exp_in, parsed_page.exp_in)?;
        tot_res_in = checked_add_u64(tot_res_in, parsed_page.res_in)?;
        tot_exp_ref = checked_add_u64(tot_exp_ref, parsed_page.exp_ref)?;
        tot_res_ref = checked_add_u64(tot_res_ref, parsed_page.res_ref)?;
        actual_data_explained = checked_add_u64(actual_data_explained, parsed_page.data_explained)?;
        for o in parsed_page.assigned_owners {
            all_assigned_owners.push(o, fuel)?;
        }
        if let Some(r) = parsed_page.page.raster {
            page_rasters.push(r, fuel)?;
        }
        pages.push(parsed_page.page, fuel)?;
    }

    if let Some(subset) = &page_subset {
        for (idx, &pno) in subset.iter().enumerate() {
            if pno > max_pages {
                return Err(Error::SemanticViolation {
                    path: format!("$.page_subset[{idx}]"),
                    detail: format!("page {pno} exceeds max declared page_count {max_pages}"),
                });
            }
            if idx > 0 && pno <= subset[idx - 1] {
                return Err(Error::SemanticViolation {
                    path: format!("$.page_subset[{idx}]"),
                    detail: "page_subset must be strictly ascending".to_string(),
                });
            }
        }
        if page_numbers.as_ref() != subset.as_slice() {
            return Err(Error::SemanticViolation {
                path: "$.pages".to_string(),
                detail: format!(
                    "page_subset requires pages {subset:?}, got {:?}",
                    page_numbers.as_ref()
                ),
            });
        }
    } else {
        let complete = page_numbers.len() as u64 == max_pages
            && page_numbers
                .iter()
                .enumerate()
                .all(|(i, &p)| p == i as u64 + 1);
        if !complete {
            return Err(Error::SemanticViolation {
                path: "$.pages".to_string(),
                detail: format!(
                    "whole-document comparison requires complete pages 1..={max_pages}, got {:?}",
                    page_numbers.as_ref()
                ),
            });
        }
    }

    let total_atoms = checked_add_u64(tot_in, tot_ref)?;
    let inventory_data_total = validate_owner_inventory(
        profile,
        total_atoms,
        &all_assigned_owners,
        owner_inventory.as_ref(),
        fuel,
    )?;

    let redraw_tally = DocRedrawTally {
        tot_in,
        tot_ref,
        tot_same,
        tot_moved,
        tot_in_only,
        tot_ref_only,
        global_max_shift,
        total_pages: pages.len(),
    };
    let redraw_metrics = parse_and_verify_redraw_metrics(
        require_field(root, "redraw_metrics", "$.redraw_metrics")?,
        &redraw_tally,
        &page_rasters,
        fuel,
    )?;

    let semantic_tally = DocSemanticTally {
        profile,
        tot_in,
        tot_ref,
        tot_exp_in,
        tot_res_in,
        tot_exp_ref,
        tot_res_ref,
        actual_data_explained,
        inventory_data_total,
    };
    let semantic_scores = parse_and_verify_semantic_scores(
        require_field(root, "semantic_scores", "$.semantic_scores")?,
        &semantic_tally,
        fuel,
    )?;

    Ok(PageDiffDocument {
        profile,
        input: input_pin,
        reference: reference_pin,
        tolerance_pt,
        coord_origin,
        pages: pages.into_vec(),
        page_subset,
        owner_inventory,
        redraw_metrics,
        semantic_scores,
    })
}

fn parse_document_pin(
    ordinals: &Ordinals,
    node: JsonRef<'_>,
    path: &str,
    fuel: &mut Fuel,
) -> Result<DocumentPin> {
    check_object_keys(
        node,
        path,
        &[
            "digest_sha256",
            "page_count",
            "source_id",
            "icc_profile_sha256",
        ],
        fuel,
    )?;
    let digest = Sha256Hex::parse(require_str(
        node,
        "digest_sha256",
        &format!("{path}.digest_sha256"),
    )?)?;
    let page_count = ordinals.parse(
        require_field(node, "page_count", &format!("{path}.page_count"))?,
        &format!("{path}.page_count"),
    )?;
    let source_id = match node.get("source_id") {
        Some(n) => {
            let JsonKind::String(s) = n.kind() else {
                return Err(Error::SchemaViolation {
                    path: format!("{path}.source_id"),
                    detail: "expected string".to_string(),
                });
            };
            Some(SingleLineIdentifier::parse(s)?)
        }
        None => None,
    };
    let icc_profile_sha256 = match node.get("icc_profile_sha256") {
        Some(n) => {
            let JsonKind::String(s) = n.kind() else {
                return Err(Error::SchemaViolation {
                    path: format!("{path}.icc_profile_sha256"),
                    detail: "expected string".to_string(),
                });
            };
            Some(Sha256Hex::parse(s)?)
        }
        None => None,
    };
    DocumentPin::new(digest, page_count, source_id, icc_profile_sha256)
}

fn parse_page_subset(
    ordinals: &Ordinals,
    node: JsonRef<'_>,
    path: &str,
    fuel: &mut Fuel,
) -> Result<Vec<u64>> {
    let JsonKind::Array(len) = node.kind() else {
        return Err(Error::SchemaViolation {
            path: path.to_string(),
            detail: "expected array of positive integers".to_string(),
        });
    };
    if len == 0 {
        return Err(Error::SchemaViolation {
            path: path.to_string(),
            detail: "page_subset must have at least 1 item".to_string(),
        });
    }
    let mut out: BoundedVec<u64> = BoundedVec::new();
    out.try_reserve_exact(len, fuel)?;
    for i in 0..len {
        let el = node.element(i).ok_or_else(|| Error::SchemaViolation {
            path: format!("{path}[{i}]"),
            detail: "missing element".to_string(),
        })?;
        let p = ordinals.parse(el, &format!("{path}[{i}]"))?;
        if p == 0 {
            return Err(Error::InvalidNumber {
                path: format!("{path}[{i}]"),
                detail: "page number must be >= 1".to_string(),
            });
        }
        out.push(p, fuel)?;
    }
    Ok(out.into_vec())
}

fn parse_owner_inventory(node: JsonRef<'_>, path: &str, fuel: &mut Fuel) -> Result<OwnerInventory> {
    check_object_keys(
        node,
        path,
        &["inventory_digest_sha256", "inventory_source", "owners"],
        fuel,
    )?;
    let digest = Sha256Hex::parse(require_str(
        node,
        "inventory_digest_sha256",
        &format!("{path}.inventory_digest_sha256"),
    )?)?;
    let source = SingleLineIdentifier::parse(require_str(
        node,
        "inventory_source",
        &format!("{path}.inventory_source"),
    )?)?;
    let owners_node = require_field(node, "owners", &format!("{path}.owners"))?;
    let JsonKind::Array(len) = owners_node.kind() else {
        return Err(Error::SchemaViolation {
            path: format!("{path}.owners"),
            detail: "expected array".to_string(),
        });
    };
    let mut owners: BoundedVec<OwnerInventoryEntry> = BoundedVec::new();
    owners.try_reserve_exact(len, fuel)?;
    for i in 0..len {
        let el = owners_node
            .element(i)
            .ok_or_else(|| Error::SchemaViolation {
                path: format!("{path}.owners[{i}]"),
                detail: "missing element".to_string(),
            })?;
        let ep = format!("{path}.owners[{i}]");
        check_object_keys(el, &ep, &["owner_id", "role", "expected_atoms"], fuel)?;
        let owner_id = OwnerId::parse(require_str(el, "owner_id", &format!("{ep}.owner_id"))?)?;
        let role_str = require_str(el, "role", &format!("{ep}.role"))?;
        let role = SemanticRole::from_wire(role_str).ok_or_else(|| Error::SchemaViolation {
            path: format!("{ep}.role"),
            detail: format!("unknown semantic role '{}'", escape_control_chars(role_str)),
        })?;
        let expected_atoms = parse_u64(
            require_field(el, "expected_atoms", &format!("{ep}.expected_atoms"))?,
            &format!("{ep}.expected_atoms"),
        )?;
        owners.push(
            OwnerInventoryEntry::new(owner_id, role, expected_atoms)?,
            fuel,
        )?;
    }
    Ok(OwnerInventory {
        inventory_digest_sha256: digest,
        inventory_source: source,
        owners: owners.into_vec(),
    })
}

fn check_count(actual: u64, expected: u64, path: &str) -> Result<()> {
    if actual != expected {
        return Err(Error::SemanticViolation {
            path: path.to_string(),
            detail: format!("expected {expected}, got {actual}"),
        });
    }
    Ok(())
}

fn build_atom_index<'a>(
    atoms: &'a [PageAtom],
    fuel: &mut Fuel,
) -> Result<BoundedVec<(&'a str, usize)>> {
    let mut index: BoundedVec<(&'a str, usize)> = BoundedVec::new();
    index.try_reserve_exact(atoms.len(), fuel)?;
    for (i, a) in atoms.iter().enumerate() {
        index.push((a.atom_id().as_str(), i), fuel)?;
    }
    charge_sort_steps(index.len(), fuel)?;
    weavon_base::sort::sort_unstable_by(&mut index, |a, b| a.0.cmp(b.0));
    Ok(index)
}

fn lookup_atom(index: &[(&str, usize)], id: &str) -> Option<usize> {
    index
        .binary_search_by(|entry| entry.0.cmp(id))
        .ok()
        .map(|pos| index[pos].1)
}

struct Header {
    profile: DiffProfile,
    input_pin: DocumentPin,
    reference_pin: DocumentPin,
    tol_dec: ExactDec,
    tolerance_pt: TolerancePt,
    coord_origin: CoordOrigin,
    page_subset: Option<Vec<u64>>,
    owner_inventory: Option<OwnerInventory>,
}
fn parse_header(root: JsonRef<'_>, ordinals: &Ordinals, fuel: &mut Fuel) -> Result<Header> {
    check_object_keys(
        root,
        "$",
        &[
            "schema",
            "schema_version",
            "profile",
            "input",
            "reference",
            "tolerance_pt",
            "coord_origin",
            "pages",
            "page_subset",
            "owner_inventory",
            "redraw_metrics",
            "semantic_scores",
        ],
        fuel,
    )?;

    let schema = require_str(root, "schema", "$.schema")?;
    if schema != SCHEMA_NAME {
        return Err(Error::SchemaViolation {
            path: "$.schema".to_string(),
            detail: format!(
                "expected '{SCHEMA_NAME}', got '{}'",
                escape_control_chars(schema)
            ),
        });
    }
    let schema_version = require_str(root, "schema_version", "$.schema_version")?;
    if schema_version != SCHEMA_VERSION {
        return Err(Error::SchemaViolation {
            path: "$.schema_version".to_string(),
            detail: format!(
                "expected '{SCHEMA_VERSION}', got '{}'",
                escape_control_chars(schema_version)
            ),
        });
    }

    let profile_str = require_str(root, "profile", "$.profile")?;
    let profile = DiffProfile::from_wire(profile_str).ok_or_else(|| Error::SchemaViolation {
        path: "$.profile".to_string(),
        detail: format!("unknown profile '{}'", escape_control_chars(profile_str)),
    })?;

    let input_pin = parse_document_pin(
        ordinals,
        require_field(root, "input", "$.input")?,
        "$.input",
        fuel,
    )?;
    let reference_pin = parse_document_pin(
        ordinals,
        require_field(root, "reference", "$.reference")?,
        "$.reference",
        fuel,
    )?;

    let (tol_f64, tol_dec) = parse_nonnegative(
        require_field(root, "tolerance_pt", "$.tolerance_pt")?,
        "$.tolerance_pt",
    )?;
    if tol_dec.cmp_exact(&ExactDec::from_wire_f64(TolerancePt::MAX_PT)) == Ordering::Greater {
        return Err(Error::InvalidNumber {
            path: "$.tolerance_pt".into(),
            detail: "tolerance exceeds 72 pt".into(),
        });
    }
    let tolerance_pt = TolerancePt::new(tol_f64)?;

    let coord_str = require_str(root, "coord_origin", "$.coord_origin")?;
    let coord_origin = CoordOrigin::from_wire(coord_str).ok_or_else(|| Error::SchemaViolation {
        path: "$.coord_origin".to_string(),
        detail: format!("unknown coord_origin '{}'", escape_control_chars(coord_str)),
    })?;

    let page_subset = match root.get("page_subset") {
        Some(node) => Some(parse_page_subset(ordinals, node, "$.page_subset", fuel)?),
        None => None,
    };

    let owner_inventory = match root.get("owner_inventory") {
        Some(node) => Some(parse_owner_inventory(node, "$.owner_inventory", fuel)?),
        None => None,
    };

    Ok(Header {
        profile,
        input_pin,
        reference_pin,
        tol_dec,
        tolerance_pt,
        coord_origin,
        page_subset,
        owner_inventory,
    })
}
mod syntax;
use syntax::*;
mod atoms;
use atoms::*;
mod page;
use page::*;
mod summary;
use summary::*;
mod metrics;
use metrics::*;
mod write;
use write::*;
