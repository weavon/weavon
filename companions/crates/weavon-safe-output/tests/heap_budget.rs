#[path = "../../../tests/heap.rs"]
mod heap;
#[path = "boundary/support.rs"]
pub mod support;
use support::{chunk, fixtures, sample_atom};
use weavon_base::{
    BudgetError, Fuel,
    deflate::{Encoding, encode_zlib},
};
use weavon_safe_output::{
    AcceptResult, GrammarId::SafeImageV1, PreservationVerdict, accept_recursive,
    verify_preservation,
};

#[test]
fn control_counting_allocator_fuel_honesty() {
    for (g, bytes) in &fixtures() {
        let mut f = Fuel::new(16_000_000, 64_000_000, 32);

        let (res, peak) = heap::measure(|| accept_recursive(*g, bytes, &mut f));

        let fuel_charged = 16_000_000 - f.bytes_left();
        assert!(matches!(res, Ok(AcceptResult::Accepted { .. })));
        assert_eq!(f.depth(), 0);
        assert!(peak <= fuel_charged);
        if fuel_charged > 0 {
            let mut short = Fuel::new(fuel_charged - 1, 64_000_000, 32);
            assert_eq!(
                accept_recursive(*g, bytes, &mut short),
                Err(BudgetError::BytesExhausted)
            );
        }
    }

    let atoms = [
        sample_atom("a", "p"),
        sample_atom("b", "p"),
        sample_atom("c", "p"),
    ];
    let mut f = Fuel::new(16_000_000, 64_000_000, 32);

    let (v, peak) = heap::measure(|| verify_preservation(&atoms, &atoms, &[3], &[3], &[], &mut f));

    assert!(matches!(v, Ok(PreservationVerdict::Preserved { .. })));
    assert!(peak <= 16_000_000 - f.bytes_left());

    let payload = vec![0u8; 1_048_576];
    let z = encode_zlib(
        &payload,
        Encoding::Fixed,
        &mut Fuel::new(64_000_000, 64_000_000, 32),
    )
    .unwrap();
    let mut bomb_png = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(
        &mut bomb_png,
        b"IHDR",
        &[0, 0, 1, 0, 0, 0, 16, 0, 8, 0, 0, 0, 0],
    );
    chunk(&mut bomb_png, b"IDAT", &z);
    chunk(&mut bomb_png, b"IEND", &[]);
    let mut tiny = Fuel::new(4096, 10_000_000, 32);

    let (bomb_res, bomb_peak) =
        heap::measure(|| accept_recursive(SafeImageV1, &bomb_png, &mut tiny));

    assert_eq!(bomb_res, Err(BudgetError::BytesExhausted));
    assert_eq!(tiny.depth(), 0);
    assert!(bomb_peak <= 8192);
}
