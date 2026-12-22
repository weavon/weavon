use super::*;

#[kani::proof]
fn check_range_accepts_exactly_the_ranges_inside_the_sequence() {
    let (at, len, size): (u32, u32, usize) = (kani::any(), kani::any(), kani::any());
    let end = u128::from(at) + u128::from(len);
    match check_range(at, len, size) {
        Some((from, to)) => {
            assert!(from as u128 == u128::from(at) && to as u128 == end);
            assert!(end <= size as u128);
        }
        None => {
            assert!(end > size as u128);
        }
    }
}

const MEMORY: usize = 16;

#[kani::proof]
fn slice_and_slice_mut_give_exactly_the_ranges_inside_the_memory() {
    let mut memory = [0u8; MEMORY];
    let size: usize = kani::any();
    kani::assume(size <= MEMORY);
    let (at, len): (u64, u64) = (kani::any(), kani::any());
    let inside = u128::from(at) + u128::from(len) <= size as u128;
    let shared = slice(&memory[..size], at, len).ok();
    assert!(shared.is_some() == inside);
    if let Some(bytes) = shared {
        assert!(bytes.len() as u64 == len);
        assert!(bytes.as_ptr() as usize - memory.as_ptr() as usize == at as usize);
    }
    let start = memory.as_ptr() as usize;
    let unique = slice_mut(&mut memory[..size], at, len).ok();
    assert!(unique.is_some() == inside);
    if let Some(bytes) = unique {
        assert!(bytes.len() as u64 == len);
        assert!(bytes.as_ptr() as usize - start == at as usize);
    }
}
