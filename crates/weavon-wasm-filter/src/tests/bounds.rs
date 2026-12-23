use crate::exec::{check_range, slice, slice_mut};
use crate::plugin::memory_range;

use super::PluginErrorCode;

const PAGE: u64 = 1 << 16;
const U32_MAX: u64 = u32::MAX as u64;
const EDGES: [u64; 14] = [
    0,
    1,
    2,
    PAGE - 1,
    PAGE,
    PAGE + 1,
    U32_MAX - 1,
    U32_MAX,
    U32_MAX + 1,
    i64::MAX as u64,
    i64::MAX as u64 + 1,
    u64::MAX - U32_MAX,
    u64::MAX - 1,
    u64::MAX,
];

fn edges<T: TryFrom<u64>>() -> impl Iterator<Item = T> {
    EDGES.into_iter().filter_map(|edge| T::try_from(edge).ok())
}

#[test]
fn memory_range_accepts_a_range_up_to_the_last_byte_and_no_further() {
    let bounds = Err(PluginErrorCode::MemoryBounds);
    for (ptr, len, memory_len, expected) in [
        (0, 0, 0, Ok(0..0)),
        (0, 1, 0, bounds.clone()),
        (1, 0, 0, bounds.clone()),
        (0, 1, 1, Ok(0..1)),
        (1, 0, 1, Ok(1..1)),
        (1, 1, 1, bounds.clone()),
        (65_535, 1, 65_536, Ok(65_535..65_536)),
        (65_535, 2, 65_536, bounds.clone()),
        (1, usize::MAX, 65_536, bounds.clone()),
        (2, usize::MAX, usize::MAX, bounds.clone()),
        (u32::MAX, usize::MAX, 65_536, bounds.clone()),
        (1, usize::MAX - 1, usize::MAX, Ok(1..usize::MAX)),
        (0, usize::MAX, usize::MAX, Ok(0..usize::MAX)),
    ] {
        assert_eq!(
            memory_range(ptr, len, memory_len),
            expected,
            "{ptr} {len} {memory_len}"
        );
    }
}

#[test]
fn each_pair_of_edge_values_agrees_with_the_sum_in_128_bits() {
    for ptr in edges::<u32>() {
        for memory_len in edges::<usize>() {
            for len in edges::<usize>() {
                let inside = u128::from(ptr) + len as u128 <= memory_len as u128;
                let range = memory_range(ptr, len, memory_len);
                assert_eq!(range.is_ok(), inside, "{ptr} {len} {memory_len}");
                if let Ok(range) = range {
                    assert_eq!((range.start, range.len()), (ptr as usize, len));
                }
            }
            for len in edges::<u32>() {
                let end = u64::from(ptr) + u64::from(len);
                let inside = u128::from(end) <= memory_len as u128;
                assert_eq!(
                    check_range(ptr, len, memory_len),
                    inside.then_some((ptr as usize, end as usize)),
                    "{ptr} {len} {memory_len}"
                );
            }
        }
    }
}

#[test]
fn a_slice_of_the_memory_has_exactly_the_requested_bytes() {
    let mut memory: Vec<u8> = (0..17).collect();
    let small = 0..=18;
    for at in small.clone().chain(EDGES) {
        for len in small.clone().chain(EDGES) {
            let expected: Option<Vec<u8>> = (u128::from(at) + u128::from(len) <= 17)
                .then(|| (at as u8..(at + len) as u8).collect());
            assert_eq!(
                slice(&memory, at, len).ok(),
                expected.as_deref(),
                "{at} {len}"
            );
            assert_eq!(
                slice_mut(&mut memory, at, len).ok().as_deref(),
                expected.as_deref(),
                "{at} {len}"
            );
        }
    }
}
