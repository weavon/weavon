use weavon_core::byte_source::SliceSource;

use super::*;

#[kani::proof]
fn memory_range_accepts_exactly_the_ranges_inside_the_memory() {
    let (ptr, len, memory_len): (u32, usize, usize) = (kani::any(), kani::any(), kani::any());
    let end = u128::from(ptr) + len as u128;
    match memory_range(ptr, len, memory_len) {
        Ok(range) => {
            assert!(range.start as u128 == u128::from(ptr));
            assert!(range.end as u128 == end);
            assert!(end <= memory_len as u128);
        }
        Err(code) => {
            assert!(code == PluginErrorCode::MemoryBounds);
            assert!(end > memory_len as u128);
        }
    }
}

fn with_any_io(check: impl FnOnce(&PluginIo<'_>)) {
    let source = SliceSource([0u8; 0]);
    let mut out = io::sink();
    let size: i64 = kani::any();
    kani::assume(size >= 0);
    check(&PluginIo {
        source: &source,
        size,
        out: &mut out,
        limits: PluginLimits {
            max_read_chunk: kani::any(),
            max_output_bytes: kani::any(),
            ..PluginLimits::default()
        },
        bytes_read: kani::any(),
        bytes_written: kani::any(),
        writer_error: None,
    });
}

#[kani::proof]
fn check_read_gives_a_range_inside_the_memory_and_the_input() {
    let (offset, ptr, len, memory_len): (i64, u32, i32, usize) =
        (kani::any(), kani::any(), kani::any(), kani::any());
    with_any_io(|io| {
        if let Ok((start, range)) = io.check_read(offset, ptr, len, memory_len) {
            assert!(i128::from(start) == i128::from(offset));
            assert!(range.start as u128 == u128::from(ptr));
            assert!(range.start <= range.end && range.end <= memory_len);
            assert!(range.len() <= io.limits.max_read_chunk);
            assert!(range.len() as i128 <= i128::from(len));
            let input_left = (i128::from(io.size) - i128::from(offset)).max(0);
            assert!(range.len() as i128 <= input_left);
        }
    });
}

#[kani::proof]
fn check_write_gives_the_whole_range_inside_the_memory_and_the_output_limit() {
    let (ptr, len, memory_len): (u32, i32, usize) = (kani::any(), kani::any(), kani::any());
    with_any_io(|io| {
        if let Ok(range) = io.check_write(ptr, len, memory_len) {
            assert!(range.start as u128 == u128::from(ptr));
            assert!(range.len() as i128 == i128::from(len));
            assert!(range.end <= memory_len);
            let total = u128::from(io.bytes_written) + range.len() as u128;
            assert!(total <= io.limits.max_output_bytes as u128);
        }
    });
}
