use crate::{BoundedBuf, Error, Fuel, Result, relation::WITNESS_BYTES};
use weavon_base::BoundedVec;

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Store,
    Load,
    Success,
    Idle,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Row {
    pc: u32,
    addr: u32,
    data: u8,
    op: Op,
}
const ACCESSES: usize = 2 * WITNESS_BYTES;
const ROWS: usize = (ACCESSES + 1).next_power_of_two();

fn instruction(pc: usize) -> (usize, Op) {
    match pc {
        0..WITNESS_BYTES => (pc, Op::Store),
        WITNESS_BYTES..ACCESSES => (pc - WITNESS_BYTES, Op::Load),
        ACCESSES => (0, Op::Success),
        _ => (0, Op::Idle),
    }
}
fn program(tape: &[u8], f: &mut Fuel) -> Result<BoundedVec<Row>> {
    if tape.len() != WITNESS_BYTES {
        return Err(Error::Constraint);
    }
    let mut rows = BoundedVec::new();
    rows.try_reserve_exact(ROWS, f)?;
    f.step(ROWS)?;
    for pc in 0..ROWS {
        let (addr, op) = instruction(pc);
        let data = if pc < ACCESSES { tape[addr] } else { 0 };
        rows.push(
            Row {
                pc: pc as u32,
                addr: addr as u32,
                data,
                op,
            },
            f,
        )?;
    }
    Ok(rows)
}
fn validate(rows: &[Row], tape: &[u8], f: &mut Fuel) -> Result<BoundedBuf> {
    if rows.len() != ROWS || tape.len() != WITNESS_BYTES {
        return Err(Error::Constraint);
    }
    f.step(ROWS * 40)?;
    let mut sorted = BoundedVec::new();
    sorted.extend_from_slice(&rows[..ACCESSES], f)?;
    sorted.sort_unstable_by_key(|r| (r.addr, r.pc));
    let mut output = BoundedBuf::new();
    output.try_reserve_exact(WITNESS_BYTES, f)?;
    for (pc, row) in rows.iter().enumerate() {
        let (addr, op) = instruction(pc);
        if row.pc as usize != pc
            || row.op != op
            || row.addr as usize != addr
            || (op == Op::Store && row.data != tape[addr])
            || (pc >= ACCESSES && row.data != 0)
        {
            return Err(Error::Constraint);
        }
    }
    for (addr, &[write, read]) in sorted.as_chunks::<2>().0.iter().enumerate() {
        if write != rows[addr] || read != rows[WITNESS_BYTES + addr] || write.data != read.data {
            return Err(Error::Constraint);
        }
        output.push(read.data, f)?;
    }
    Ok(output)
}
pub(crate) fn replay(tape: &[u8], f: &mut Fuel) -> Result<BoundedBuf> {
    let rows = program(tape, f)?;
    validate(&rows, tape, f)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_transition_and_permutation_changes() -> Result<()> {
        let tape = [9; WITNESS_BYTES];
        let f = &mut Fuel::new(1 << 26, 1 << 26, 4);
        let mut rows = program(&tape, f)?;
        let mut check = |i: usize, mutate: fn(&mut Row)| {
            let was = rows[i];
            mutate(&mut rows[i]);
            assert_eq!(validate(&rows, &tape, f), Err(Error::Constraint));
            rows[i] = was;
        };
        check(0, |r| r.pc += 1);
        check(5, |r| r.addr += 1);
        check(WITNESS_BYTES, |r| r.data ^= 1);
        check(ACCESSES - 1, |r| r.op = Op::Success);
        check(ACCESSES, |r| r.op = Op::Idle);
        check(ROWS - 1, |r| r.data = 1);
        Ok(())
    }
}
