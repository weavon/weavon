//! The budgets of `weavon-base` and `weavon-opc-kernel` against the requests that the
//! global allocator gets.
//!
//! The probes need an `unsafe` allocator, so they are here and not in
//! those crates, which forbid `unsafe` code. A program has one global
//! allocator, so they have a test program of their own.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use weavon_base::deflate::{
    DeflateError, Encoding, Trailing, decode_raw, decode_zlib, encode_zlib,
};
use weavon_base::json::{JsonError, JsonValue};
use weavon_base::xml::{XmlError, XmlReader, XmlWriter};
use weavon_base::{BoundedBuf, BudgetError, Fuel, alloc_zeroed_bounded, reserve_bounded};
use weavon_opc_kernel::opc::Package;
use weavon_opc_kernel::zip::{self, Index};
use weavon_opc_kernel::{Error, ReadAt, Session, Sink};

#[path = "../../weavon-opc-kernel/tests/support/mod.rs"]
mod support;

#[derive(Default, Clone, Copy, Debug)]
struct Count {
    live: usize,
    peak: usize,
    max_request: usize,
    denied: usize,
    limit: usize,
}

thread_local! {
    static TRACK: Cell<Option<Count>> = const { Cell::new(None) };
}

/// Counts a change of a block from `old` to `new` bytes. It returns `false` for
/// a request above the limit.
fn resize(old: usize, new: usize) -> bool {
    TRACK.with(|cell| {
        let Some(mut count) = cell.get() else {
            return true;
        };
        count.max_request = count.max_request.max(new);
        let live = count.live.saturating_sub(old).saturating_add(new);
        let ok = live <= count.limit;
        if ok {
            count.live = live;
            count.peak = count.peak.max(live);
        } else {
            count.denied += 1;
        }
        cell.set(Some(count));
        ok
    })
}

fn metered_alloc(old: usize, new: usize, allocate: impl FnOnce() -> *mut u8) -> *mut u8 {
    let previous = TRACK.get();
    if !resize(old, new) {
        return std::ptr::null_mut();
    }
    let ptr = allocate();
    if ptr.is_null() {
        TRACK.set(previous.map(|count| Count {
            max_request: count.max_request.max(new),
            ..count
        }));
    }
    ptr
}

struct Meter;

#[global_allocator]
static ALLOCATOR: Meter = Meter;

// SAFETY: Each block comes from `System`, and each method gives `System` the
// pointer and the layout of its caller without a change. A refused request
// returns null, which the contract permits, and it leaves an old block as it
// is. The count is in thread-local storage with a constant start value and no
// destructor, so no method allocates or panics.
#[allow(
    unsafe_code,
    reason = "GlobalAlloc wrapper that counts and calls System"
)]
unsafe impl GlobalAlloc for Meter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: The caller keeps the contract of `GlobalAlloc::alloc`.
        metered_alloc(0, layout.size(), || unsafe { System.alloc(layout) })
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        resize(layout.size(), 0);
        // SAFETY: The caller keeps the contract of `GlobalAlloc::dealloc`.
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // SAFETY: The caller keeps the contract of `GlobalAlloc::realloc`.
        metered_alloc(layout.size(), size, || unsafe {
            System.realloc(ptr, layout, size)
        })
    }
}

/// Runs `run` with a limit on the live bytes of this thread.
fn measure(limit: usize, run: impl FnOnce()) -> Count {
    TRACK.set(Some(Count {
        limit,
        ..Count::default()
    }));
    run();
    let count = TRACK.replace(None).unwrap_or_default();
    assert_eq!(count.live, 0);
    assert!(count.peak <= limit);
    count
}

#[test]
fn parsed_lengths_never_reach_the_allocator_above_budget() {
    let cap = 4096;
    let rejected = measure(cap, || {
        let mut f = Fuel::new(cap, usize::MAX, 8);
        for header in [1_000_000_000_000_000u64, u64::MAX, u32::MAX.into(), 4097] {
            let count =
                usize::try_from(u64::from_be_bytes(header.to_be_bytes())).unwrap_or(usize::MAX);
            assert!(alloc_zeroed_bounded(count, &mut f).is_err());
            assert!(reserve_bounded(&mut Vec::<[u8; 32]>::new(), count, &mut f).is_err());
        }
        for (columns, channels, bits) in [
            (u32::MAX as usize, 4usize, 16usize),
            (usize::MAX, 255, 16),
            (1 << 28, 3, 8),
        ] {
            let row = columns
                .checked_mul(channels)
                .and_then(|v| v.checked_mul(bits))
                .map(|n| n.div_ceil(8))
                .and_then(|v| v.checked_add(1))
                .ok_or(BudgetError::Overflow);
            assert!(row.and_then(|n| alloc_zeroed_bounded(n, &mut f)).is_err());
        }
        let mut buf = BoundedBuf::new();
        assert!(buf.try_reserve_exact(usize::MAX, &mut f).is_err());
        assert_eq!(f.bytes_left(), cap);
    });
    assert_eq!(
        (rejected.peak, rejected.max_request, rejected.denied),
        (0, 0, 0)
    );
    let valid = measure(cap, || {
        let mut f = Fuel::new(cap, usize::MAX, 1);
        let mut buf = BoundedBuf::new();
        for _ in 0..cap {
            assert!(buf.push(42, &mut f).is_ok());
        }
        assert_eq!(buf.push(1, &mut f), Err(BudgetError::BytesExhausted));
        assert_eq!(buf.len(), cap);
        std::hint::black_box(buf);
    });
    assert_eq!((valid.peak, valid.denied), (cap, 0));
    let failure = measure(0, || {
        assert_eq!(
            alloc_zeroed_bounded(64, &mut Fuel::new(64, 64, 1)),
            Err(BudgetError::BytesExhausted)
        );
    });
    assert_eq!(failure.denied, 1);
}

#[test]
fn high_ratio_stream_stops_at_the_output_limit() -> Result<(), DeflateError> {
    let data = vec![b'a'; 18_000_000];
    let z = encode_zlib(
        &data,
        Encoding::Fixed,
        &mut Fuel::new(256_000, 20_000_000, 0),
    )?;
    assert!(z.len() < 130_000);
    let limit = 65_536;
    let count = measure(limit, || {
        let mut fuel = Fuel::new(limit, 64_000_000, 0);
        assert_eq!(
            decode_zlib(&z, Trailing::Strict, &mut fuel),
            Err(DeflateError::Budget(BudgetError::BytesExhausted))
        );
    });
    assert_eq!(count.denied, 0);
    assert!(count.peak > 0);
    assert_eq!(
        decode_zlib(
            &z,
            Trailing::Strict,
            &mut Fuel::new(data.len(), 64_000_000, 0)
        )?,
        data
    );
    Ok(())
}

#[test]
fn parsed_container_lengths_fail_before_reserving_missing_payloads() {
    let counts = measure(32, || {
        for packet in [
            &[1, 255, 255, 0, 0][..],
            &[1, 42, 0, 213, 255, 1],
            &[1, 1, 0, 0, 0],
        ] {
            assert!(matches!(
                decode_raw(packet, &mut Fuel::new(32, 100000, 0)),
                Err(DeflateError::Truncated | DeflateError::Block)
            ));
        }
    });
    assert_eq!((counts.max_request, counts.denied), (0, 0));
}

#[test]
fn all_document_buffers_share_one_limit() {
    let json = format!("[{}null]", r#"{"\u0061":"é"},"#.repeat(5000));
    let xml = format!("<doc>{}</doc>", r#"<p a="&amp;"/>"#.repeat(5000));
    for cap in [0, 1, 15, 256, 4096, 7777] {
        let stats = measure(cap, || {
            let mut f = Fuel::new(cap, 1000000, 8);
            assert_eq!(
                JsonValue::parse(&json, &mut f).err(),
                Some(JsonError::Budget(BudgetError::BytesExhausted))
            );
            let mut f = Fuel::new(cap, 1000000, 8);
            assert_eq!(
                XmlReader::new(&xml, &mut f).try_for_each(|item| item.map(drop)),
                Err(XmlError::Budget(BudgetError::BytesExhausted))
            );
            let mut f = Fuel::new(cap, 1000000, 8);
            let mut writer = XmlWriter::new(&mut f);
            assert_eq!(
                writer.start("p", &[]).and_then(|()| writer.text(&xml)),
                Err(XmlError::Budget(BudgetError::BytesExhausted))
            );
        });
        assert_eq!(stats.denied, 0);
        assert!(stats.max_request <= cap);
    }
}

#[test]
fn growth_charges_only_the_capacity_increase() -> Result<(), BudgetError> {
    let mut fuel = Fuel::new(65_536, 0, 0);
    let mut buf = BoundedBuf::new();
    buf.extend_zeroed(65_535, &mut fuel)?;
    assert_eq!(fuel.bytes_left(), 1);
    buf.push(1, &mut fuel)?;
    assert_eq!(fuel.bytes_left(), 0);
    assert_eq!(buf.len(), 65_536);
    Ok(())
}

#[test]
fn null_reallocation_keeps_the_original_live_count() {
    let count = measure(8, || {
        assert!(resize(0, 4));
        assert!(metered_alloc(4, 8, std::ptr::null_mut).is_null());
        assert!(resize(4, 0));
    });
    assert_eq!((count.peak, count.max_request, count.denied), (4, 8, 0));
}

#[test]
fn a_failed_reallocation_preserves_the_original_buffer() {
    let count = measure(4, || {
        let mut fuel = Fuel::new(16, 10, 0);
        let mut buf = BoundedBuf::new();
        assert!(buf.extend_from_slice(b"abcd", &mut fuel).is_ok());
        assert_eq!(buf.push(b'e', &mut fuel), Err(BudgetError::BytesExhausted));
        assert_eq!(&*buf, b"abcd");
    });
    assert_eq!((count.peak, count.denied), (4, 1));
}

/// Gives its bytes to a caller that must bring a buffer.
struct Disk<'a>(&'a [u8]);

impl ReadAt for Disk<'_> {
    fn len(&self) -> u64 {
        self.0.len() as u64
    }

    fn read_exact_at(&self, offset: u64, dst: &mut [u8]) -> Result<(), Error> {
        dst.copy_from_slice(&self.0[offset as usize..][..dst.len()]);
        Ok(())
    }
}

/// Compares the output with the expected bytes and keeps none of it.
struct Expect<'a>(&'a [u8]);

impl Sink for Expect<'_> {
    fn write_all(&mut self, chunk: &[u8]) -> Result<(), Error> {
        self.0 = self.0.strip_prefix(chunk).ok_or(Error::Sink)?;
        Ok(())
    }
}

/// Returns the peaks of an edit that copies `media` and of a strict open, with an
/// archive that is not in memory.
fn package_peaks(media: &[u8]) -> Result<[usize; 2], Error> {
    let types = br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="bin" ContentType="application/octet-stream"/></Types>"#;
    let session = || support::with(Fuel::new(1 << 20, 1 << 30, 8));
    let write = |text: &[u8]| {
        let items = [
            ("[Content_Types].xml", &types[..]),
            ("a.xml", text),
            ("media.bin", media),
        ];
        let mut s: Session<'_> = support::with(Fuel::new(64 << 20, 1 << 30, 8));
        zip::write(items, &mut s)
    };
    let (before, after) = (write(b"<a/>")?, write(b"<b/>")?);
    let disk = Disk(&before);
    let mut result = Ok(());
    let edit = measure(1 << 20, || {
        result = Index::open(&disk as &dyn ReadAt, &mut session()).and_then(|index| {
            let mut out = Expect(&after);
            index.write_replacing_to(&[("a.xml", b"<b/>")], &mut session(), &mut out)?;
            assert!(out.0.is_empty());
            Ok(())
        });
    });
    result?;
    let open = measure(1 << 20, || {
        result = Package::open(&disk as &dyn ReadAt, &mut session()).map(drop);
    });
    result.map(|()| [edit.peak, open.peak])
}

#[test]
fn an_untouched_part_adds_nothing_to_the_peak() -> Result<(), Error> {
    let mut state = 1u32;
    let noise = std::iter::repeat_with(|| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state as u8
    });
    let media: Vec<u8> = noise.take(4 << 20).collect();
    let small = package_peaks(&media[..256 << 10])?;
    let large = package_peaks(&media)?;
    assert_eq!(small, large);
    assert!(large.iter().all(|&peak| peak < 200 << 10), "{large:?}");
    Ok(())
}
