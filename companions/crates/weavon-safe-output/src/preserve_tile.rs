use weavon_base::{BoundedVec, BudgetError, Fuel, hash::Digest32};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanonicalAtomRef<'a> {
    pub page: u32,
    pub atom_id: &'a str,
    pub kind_code: u8,
    pub owner_id: &'a str,
    pub role_code: u8,
    pub paint_sha256: Digest32,
    pub semantics_sha256: Digest32,
}

type Key<'a> = (u32, &'a str);

fn key<'a>(atom: &CanonicalAtomRef<'a>) -> Key<'a> {
    (atom.page, atom.atom_id)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveActionCode {
    Removed,
    Rewritten,
    Refused,
}

#[derive(Debug, Clone)]
pub struct ActiveCoverRef<'a> {
    pub action: ActiveActionCode,
    pub covered_keys: &'a [(u32, &'a str)],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TileKind {
    Same,
    Changed,
    InputOnly,
    ReferenceOnly,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TileEntry<'a> {
    pub page: u32,
    pub atom_id: &'a str,
    pub kind: TileKind,
}

#[derive(Debug, PartialEq, Eq)]
pub enum PreservationVerdict<'a> {
    Preserved {
        tiles: BoundedVec<TileEntry<'a>>,
        covered: u64,
        total: u64,
    },
    EmptyPopulation,
    ContentChanged {
        tiles: BoundedVec<TileEntry<'a>>,
        covered: u64,
        total: u64,
    },
    InvalidCoverInvariant(&'static str),
}

type Index<'a> = BoundedVec<&'a CanonicalAtomRef<'a>>;

fn before(a: Key, b: Key) -> bool {
    a < b
}

fn sort(rows: &mut Index) -> bool {
    rows.sort_unstable_by_key(|a| key(a));
    rows.is_sorted_by(|a, b| key(a) < key(b))
}

fn contains(rows: &Index, wanted: Key) -> bool {
    rows.binary_search_by_key(&wanted, |a| key(a)).is_ok()
}

fn printable(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| (b' '..=b'~').contains(&b))
}

fn charge(key: &str, size: usize, fuel: &mut Fuel) -> Result<(), BudgetError> {
    let rounds = size.max(1).ilog2() as usize + 2;
    fuel.step(key.len().max(1).saturating_mul(rounds))
}

fn index<'a>(
    rows: &'a [CanonicalAtomRef<'a>],
    counts: &[u64],
    fuel: &mut Fuel,
) -> Result<Option<Index<'a>>, BudgetError> {
    fuel.step(counts.len().saturating_add(rows.len()))?;
    let most = u32::MAX as usize;
    if counts.is_empty() || counts.len() > most || rows.len() > most {
        return Ok(None);
    }
    let mut sorted = Index::new();
    sorted.try_reserve_exact(rows.len(), fuel)?;
    let mut page = 0;
    while let Some(&count) = counts.get(page) {
        page += 1;
        for _done in 0..count {
            let Some(row) = rows.get(sorted.len()) else {
                return Ok(None);
            };
            charge(row.atom_id, rows.len(), fuel)?;
            fuel.step(row.owner_id.len())?;
            if !printable(row.atom_id) || !printable(row.owner_id) || row.page as usize != page {
                return Ok(None);
            }
            sorted.push(row, fuel)?;
        }
    }
    let whole = sorted.len() == rows.len() && sort(&mut sorted);
    Ok(if whole { Some(sorted) } else { None })
}

pub fn verify_preservation<'a>(
    original: &'a [CanonicalAtomRef<'a>],
    reconstructed: &'a [CanonicalAtomRef<'a>],
    reference_page_counts: &[u64],
    input_page_counts: &[u64],
    active_covers: &[ActiveCoverRef<'a>],
    fuel: &mut Fuel,
) -> Result<PreservationVerdict<'a>, BudgetError> {
    use {ActiveActionCode::*, PreservationVerdict::*, TileKind::*};
    fuel.step(1)?;
    let Some(reference) = index(original, reference_page_counts, fuel)? else {
        return Ok(InvalidCoverInvariant("D09 reference population"));
    };
    let Some(input) = index(reconstructed, input_page_counts, fuel)? else {
        return Ok(InvalidCoverInvariant("D09 input population"));
    };
    let mut at = 0;
    while let Some(part) = active_covers.get(at) {
        fuel.step(1)?;
        let keys = part.covered_keys;
        match part.action {
            Refused => return Ok(InvalidCoverInvariant("M05 refused disposition")),
            Removed if !keys.is_empty() => {
                return Ok(InvalidCoverInvariant("M05 removal covers content"));
            }
            _ => (),
        }
        let mut next = 0;
        while let Some(&key) = keys.get(next) {
            charge(key.1, reference.len(), fuel)?;
            if next > 0 && !before(keys[next - 1], key) || !contains(&reference, key) {
                return Ok(InvalidCoverInvariant("M05 invalid cover key"));
            }
            next += 1;
        }
        at += 1;
    }
    let mut tiles = BoundedVec::new();
    tiles.try_reserve_exact(reference.len().max(input.len()), fuel)?;
    let (mut i, mut j, mut covered) = (0, 0, 0);
    loop {
        fuel.step(1)?;
        let (atom, kind) = match (reference.get(i).copied(), input.get(j).copied()) {
            (None, None) => break,
            (Some(a), None) => (a, ReferenceOnly),
            (None, Some(b)) => (b, InputOnly),
            (Some(a), Some(b)) if before(key(a), key(b)) => (a, ReferenceOnly),
            (Some(a), Some(b)) if before(key(b), key(a)) => (b, InputOnly),
            (Some(a), Some(b)) if a == b => (a, Same),
            (Some(a), _) => (a, Changed),
        };
        let tile = TileEntry {
            page: atom.page,
            atom_id: atom.atom_id,
            kind,
        };
        tiles.push(tile, fuel)?;
        match kind {
            ReferenceOnly => i += 1,
            InputOnly => j += 1,
            Changed => (i, j) = (i + 1, j + 1),
            Same => (i, j, covered) = (i + 1, j + 1, covered + 1),
        }
    }
    let same = input_page_counts == reference_page_counts && original == reconstructed;
    Ok(match (same, reference.len() as u64) {
        (true, 0) => EmptyPopulation,
        (true, total) => Preserved {
            tiles,
            covered,
            total,
        },
        (false, total) => ContentChanged {
            tiles,
            covered,
            total,
        },
    })
}
