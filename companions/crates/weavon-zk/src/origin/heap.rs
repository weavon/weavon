use super::{
    F, HEIGHT, Hash, LENGTH, LIMB,
    code::K,
    grid::{Grid, TILE, Wiring},
    inventory::LEAVES,
    linear::LANES,
    net::{Row, WIDTH},
    pcs, sum,
};
use weavon_base::hash::Sha256;

const FIELD: usize = size_of::<F>();
const COLUMN: usize = WIDTH * FIELD;
const GATES: usize = FIELD << sum::GATE;
const ROWS: usize = HEIGHT * size_of::<Row>();
const NETS: usize = 16 << 20;
const SYMBOL: usize = size_of::<Sha256>() + 3 * size_of::<Hash>() + LANES * 4 * LIMB;
const _: () = {
    let freed = Wiring::ED.bytes() + 2 * ROWS;
    assert!((HEIGHT / TILE + LANES) * COLUMN <= freed);
    assert!(5 * GATES <= freed);
};

/// Bytes for the wiring, the filler tree and, in a prover, the rows with their copies.
pub(super) fn compile(wiring: Wiring, proving: bool) -> usize {
    let rows = if proving { 3 * ROWS } else { 0 };
    wiring.bytes() + NETS + 2 * LEAVES * size_of::<Hash>() + rows
}

/// Bytes that a verifier adds to a finished grid.
pub(super) fn verify(g: &Grid) -> usize {
    g.selected() * FIELD + 3 * g.linked_ports() / LANES + 2 * GATES + 16 * COLUMN
}

/// Bytes that a prover adds to a finished grid. The folded layers and gates reuse the
/// space of the wiring and the row copies.
pub(super) fn prove(g: &Grid) -> usize {
    let matrix = pcs::lanes(HEIGHT) * K * LIMB;
    let projected = (g.linked_ports() / LANES + g.groups.len() * WIDTH) * FIELD;
    g.selected() * FIELD + matrix + LENGTH * SYMBOL + projected + 16 * COLUMN
}
