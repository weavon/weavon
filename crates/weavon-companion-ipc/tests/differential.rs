//! Binary round trips against an independent encoder.

#[path = "support/probe.rs"]
mod probe;

#[test]
fn ten_thousand_binary_round_trips() -> weavon_companion_ipc::Result<()> {
    let stats = probe::run()?;
    assert_eq!(stats.rounds, 10_000);
    assert!(stats.body_bytes > 49 * 1024 * 1024);
    assert!(stats.fuel_steps > stats.body_bytes);
    assert!(stats.fuel_bytes > stats.body_bytes);
    Ok(())
}

#[test]
fn reference_detects_each_changed_byte() {
    let wire = b"\x02\0\0\0\x02\0\0\0\0\0\0\0{}ab";
    assert!(probe::matches_wire(wire, b"{}", b"ab"));
    for i in 0..wire.len() {
        let mut changed = *wire;
        changed[i] ^= 1;
        assert!(!probe::matches_wire(&changed, b"{}", b"ab"));
    }
    assert!(!probe::matches_wire(&wire[..15], b"{}", b"ab"));
}
