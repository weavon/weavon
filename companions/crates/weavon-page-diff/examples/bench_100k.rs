use std::time::Instant;
use weavon_base::Fuel;
use weavon_page_diff::{
    AtomId, Bbox, LedgerEntry, MatcherRules, PageAtom, Point2D, Sha256Hex, SingleLineIdentifier,
    TolerancePt, diff_page_atoms,
};

fn build_glyphs(
    prefix: &str,
    count: usize,
    shift_idx: Option<usize>,
    dx: f64,
    dy: f64,
    advance: f64,
) -> Result<Vec<PageAtom>, Box<dyn std::error::Error>> {
    let font = SingleLineIdentifier::parse("Carlito-Regular")?;
    let outline = Sha256Hex::of_bytes(b"glyph-outline-x");
    let mut atoms = Vec::with_capacity(count);
    for i in 0..count {
        let col = (i % 200) as f64;
        let row = (i / 200) as f64;
        let (sx, sy) = if shift_idx == Some(i) {
            (dx, dy)
        } else {
            (0.0, 0.0)
        };
        let ox = 36.0 + col * 2.5 + sx;
        let oy = 36.0 + row * 1.5 + sy;
        atoms.push(PageAtom::GlyphRun {
            atom_id: AtomId::parse(&format!("a_{prefix}_{i}"))?,
            paint_order: i as u64,
            bbox_pt: Bbox::new(ox, oy - 1.0, ox + 2.0, oy + 0.4)?,
            clip_id: None,
            transform: None,
            text: "X".to_string(),
            font_id: font.clone(),
            font_size_pt: 8.0,
            origin_pt: Point2D::new(ox, oy)?,
            advance_pt: advance,
            outline_digest_sha256: outline,
            glyph_count: 1,
        });
    }
    Ok(atoms)
}

fn measure_case(
    label: &str,
    input: &[PageAtom],
    reference: &[PageAtom],
    tol: TolerancePt,
    expected_norm: f64,
    expected_shifted_id: &str,
    runs: usize,
) -> Result<(), Box<dyn std::error::Error>> {
    let rules = MatcherRules::default();
    let mut times_ms = Vec::with_capacity(runs);
    let mut fuel_bytes_used = 0usize;
    let mut fuel_steps_used = 0usize;

    for _ in 0..runs {
        let initial_bytes = 64 * 1024 * 1024usize;
        let initial_steps = 50_000_000usize;
        let mut fuel = Fuel::new(initial_bytes, initial_steps, 64);
        let t0 = Instant::now();
        let res = diff_page_atoms(input, reference, tol, &rules, &mut fuel)?;
        let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;

        assert_eq!(res.summary.input_atom_count, input.len() as u64);
        assert_eq!(res.summary.reference_atom_count, reference.len() as u64);
        assert_eq!(res.summary.same_count, (input.len() - 1) as u64);
        assert_eq!(res.summary.moved_count, 1);
        assert_eq!(res.summary.input_only_count, 0);
        assert_eq!(res.summary.reference_only_count, 0);
        assert!(
            (res.summary.max_shift_pt - expected_norm).abs() <= 1e-11,
            "expected max_shift_pt {expected_norm}, got {}",
            res.summary.max_shift_pt
        );
        let moved_ids: Vec<&str> = res
            .ledger
            .iter()
            .filter_map(|e| match e {
                LedgerEntry::Moved { input_atom_id, .. } => Some(input_atom_id.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(moved_ids, vec![expected_shifted_id]);

        times_ms.push(elapsed_ms);
        fuel_bytes_used = initial_bytes - fuel.bytes_left();
        fuel_steps_used = initial_steps - fuel.steps_left();
    }

    times_ms.sort_by(|a, b| a.total_cmp(b));
    let median = times_ms[runs / 2];
    let min = times_ms[0];
    let max = times_ms[runs - 1];
    println!(
        "{label}: runs={runs} median_ms={median:.2} range_ms=[{min:.2}, {max:.2}] fuel_bytes={fuel_bytes_used} fuel_steps={fuel_steps_used}"
    );
    Ok(())
}

fn measure_adversarial_advance(
    label: &str,
    count: usize,
    runs: usize,
) -> Result<usize, Box<dyn std::error::Error>> {
    let input = build_glyphs("in", count, None, 0.0, 0.0, 2.0)?;
    let reference = build_glyphs("ref", count, None, 0.0, 0.0, 2.1)?;
    let rules = MatcherRules::default();
    let tol = TolerancePt::new(0.05)?;
    let mut times_ms = Vec::with_capacity(runs);
    let mut fuel_bytes_used = 0usize;
    let mut fuel_steps_used = 0usize;

    for _ in 0..runs {
        let initial_bytes = 64 * 1024 * 1024usize;
        let initial_steps = 50_000_000usize;
        let mut fuel = Fuel::new(initial_bytes, initial_steps, 64);
        let t0 = Instant::now();
        let res = diff_page_atoms(&input, &reference, tol, &rules, &mut fuel)?;
        let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;

        assert_eq!(res.summary.same_count, 0);
        assert_eq!(res.summary.moved_count, 0);
        assert_eq!(res.summary.input_only_count, count as u64);
        assert_eq!(res.summary.reference_only_count, count as u64);

        times_ms.push(elapsed_ms);
        fuel_bytes_used = initial_bytes - fuel.bytes_left();
        fuel_steps_used = initial_steps - fuel.steps_left();
    }

    times_ms.sort_by(|a, b| a.total_cmp(b));
    let median = times_ms[runs / 2];
    let min = times_ms[0];
    let max = times_ms[runs - 1];
    println!(
        "{label}: runs={runs} median_ms={median:.2} range_ms=[{min:.2}, {max:.2}] fuel_bytes={fuel_bytes_used} fuel_steps={fuel_steps_used}"
    );
    Ok(fuel_steps_used)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let shift_idx = 73_421usize;
    let ref_atoms = build_glyphs("ref", 100_000, Some(shift_idx), 0.0, 0.0, 2.0)?;
    let in_005 = build_glyphs("in", 100_000, Some(shift_idx), 0.03, 0.04, 2.0)?;
    let in_1e6 = build_glyphs("in", 100_000, Some(shift_idx), 1e-6, 0.0, 2.0)?;

    measure_case(
        "100k_single_0.05pt_tol_0.02",
        &in_005,
        &ref_atoms,
        TolerancePt::new(0.02)?,
        0.05,
        "a_in_73421",
        7,
    )?;
    measure_case(
        "100k_single_1e-6pt_tol_0.0",
        &in_1e6,
        &ref_atoms,
        TolerancePt::ZERO,
        1e-6,
        "a_in_73421",
        7,
    )?;

    let s2k = measure_adversarial_advance("adv_2k_equal_changed_advance", 2_000, 7)?;
    let s8k = measure_adversarial_advance("adv_8k_equal_changed_advance", 8_000, 7)?;
    assert!(
        s8k < s2k * 6,
        "adversarial steps grew faster than O(N log N): 2k={s2k}, 8k={s8k}"
    );
    Ok(())
}
