pub mod common;
use common::*;
use std::collections::BTreeMap;
use weavon_flow::LayoutDocument;
use weavon_layout_fit::*;

fn brute(heights: &[i64], caps: &[i64]) -> BTreeMap<usize, (i64, Vec<usize>)> {
    let mut best = BTreeMap::new();
    for bits in 0..(1usize << (heights.len() - 1)) {
        let mut ends = Vec::new();
        let mut used = 0;
        let mut excess = 0;
        for (i, h) in heights.iter().enumerate() {
            used += h;
            if i + 1 == heights.len() || bits & (1 << i) != 0 {
                excess += (used - caps[ends.len().min(caps.len() - 1)]).max(0);
                ends.push(i + 1);
                used = 0;
            }
        }
        let v = (excess, ends);
        let old = best.entry(v.1.len()).or_insert_with(|| v.clone());
        if v < *old {
            *old = v;
        }
    }
    best
}

#[test]
fn every_partition_on_variable_frames() {
    let d = Domain::default();
    let mut runs = 0;
    for caps in [vec![10], vec![8, 10, 9], vec![10, 8, 12]] {
        for mask in 0..32 {
            let heights: Vec<_> = (0..5)
                .map(|i| if mask & (1 << i) == 0 { 4 } else { 7 })
                .collect();
            let reference = brute(&heights, &caps);
            let min = *reference.iter().find(|(_, r)| r.0 == 0).unwrap().0;
            for target in 1..=5 {
                let mut i = base(
                    Sp(20),
                    Sp(12),
                    Sp(1),
                    heights.iter().map(|&h| fixed(1, h)).collect(),
                    target,
                );
                i.design.capacities = caps.iter().copied().map(Sp).collect();
                let fit = run(&i, &d).unwrap();
                let frame = fit.frame();
                assert_eq!(frame.selected.breaks, reference[&min.max(target)].1);
                assert_eq!(frame.frontier.len(), 1);
                assert_eq!(frame.frontier[0].page_count, min);
                let expected = &reference[&target];
                match &fit {
                    Fit::TooFull { witness, .. } => {
                        assert_eq!(min, witness.minimum_achievable_pages);
                        assert_eq!(witness.required_reduction_sp, expected.0);
                        assert_eq!(witness.partition, expected.1);
                        assert!(expected.0 > 0);
                    }
                    Fit::Feasible { .. } => assert_eq!(expected.0, 0),
                }
                runs += 1;
            }
        }
    }
    assert_eq!(runs, 480);
}

fn slot(id: &str) -> Block {
    Block::Paragraph(Paragraph {
        language: Language::En,
        content: vec![Inline::Slot(SlotId(id.into()))],
    })
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Record(u128, Vec<usize>, Vec<Choice>, Setting);

#[test]
fn all_wording_axis_and_partition_combinations() {
    let d = Domain {
        hz_scale: Axis {
            first: 9900,
            last: 10050,
            step: 50,
            denominator: 10000,
        },
        tracking: Axis {
            first: -10,
            last: 10,
            step: 10,
            denominator: 1000,
        },
        leading: Axis {
            first: 90,
            last: 100,
            step: 10,
            denominator: 100,
        },
        ..Default::default()
    };
    for cap in [182, 199, 205, 290] {
        for target in 1..=3 {
            let mut i = base(
                Sp(100),
                Sp(cap),
                Sp(100),
                vec![slot("a"), slot("b"), slot("a"), fixed(1, 25)],
                target,
            );
            i.candidates = vec![
                wording("a", 0, "AA AA", Language::En, 0),
                wording("a", 1, "AA", Language::En, 450),
                wording("b", 0, "Ω", Language::En, 0),
                wording("b", 1, "¤", Language::En, 200),
            ];
            let mut all = BTreeMap::<usize, Record>::new();
            let mut minima = BTreeMap::new();
            let mut tables = BTreeMap::new();
            for a in 0..=1 {
                for b in 0..=1 {
                    for hz in [9900i64, 9950, 10000, 10050] {
                        for track in [-10i64, 0, 10] {
                            for lead in [90i64, 100] {
                                let setting = Setting {
                                    hz_scale: hz,
                                    tracking: track,
                                    leading: lead,
                                };
                                let choices = vec![
                                    i.candidates[a].choice.clone(),
                                    i.candidates[b + 2].choice.clone(),
                                ];
                                let word_width = (hz * 100 + 5000) / 10000 + track / 10;
                                let second = if b == 0 { 101 } else { 50 };
                                if word_width > 100 || (hz * second + 5000) / 10000 > 100 {
                                    continue;
                                }
                                let lines = if a == 0 { 5 } else { 3 };
                                let mut heights = vec![lead; lines];
                                heights.push(25);
                                let partitions = brute(&heights, &[cap]);
                                let cost = (lines as u128) * 100
                                    + 450 * a as u128
                                    + 200 * b as u128
                                    + (hz - 10000).unsigned_abs() as u128
                                    + 20 * track.unsigned_abs() as u128
                                    + (100 - lead) as u128 * 100;
                                let deficit = partitions[&target].0;
                                tables.insert(
                                    (choices.clone(), setting),
                                    partitions[&target].clone(),
                                );
                                for c in &choices {
                                    let h = cap * target as i64 + deficit;
                                    let v = minima.entry(c.key()).or_insert(h as i128);
                                    *v = (*v).min(h as i128);
                                }
                                for (n, (excess, ends)) in partitions {
                                    if excess != 0 {
                                        continue;
                                    }
                                    let v = Record(cost, ends, choices.clone(), setting);
                                    let old = all.entry(n).or_insert_with(|| v.clone());
                                    if v < *old {
                                        *old = v;
                                    }
                                }
                            }
                        }
                    }
                }
            }
            let fit = run(&i, &d).unwrap();
            let frame = fit.frame();
            assert_eq!(frame.rows.len(), 96);
            for row in &frame.rows {
                let expected = tables.remove(&(row.choices.clone(), row.setting));
                assert_eq!(
                    row.relaxation
                        .as_ref()
                        .map(|v| (v.increase_sp, v.ends.clone())),
                    expected
                );
            }
            assert!(tables.is_empty());
            let record =
                |p: &Point| Record(p.total_cost, p.breaks.clone(), p.choices.clone(), p.setting);
            let mut floor = u128::MAX;
            let mut expected = Vec::new();
            for (&pages, best) in &all {
                if best.0 < floor {
                    floor = best.0;
                    expected.push((pages, best.clone()));
                }
            }
            assert_eq!(
                frame
                    .frontier
                    .iter()
                    .map(|p| (p.page_count, record(p)))
                    .collect::<Vec<_>>(),
                expected
            );
            let n = target.max(expected[0].0);
            assert_eq!(record(&frame.selected), all[&n]);
            if let Fit::TooFull { witness, .. } = &fit {
                assert_eq!(witness.cases, minima.into_iter().collect::<Vec<_>>());
                assert_eq!(
                    witness.minimum_required_bound,
                    witness.cases.iter().map(|v| v.1).min().unwrap()
                );
            }
            verify(&i, &d, &fit, &mut fuel()).unwrap();
        }
    }
}

#[test]
fn m13_oversize_and_m14_validation_before_fit_and_replay() {
    let mut i = base(
        Sp(100),
        Sp(10),
        Sp(4),
        vec![paragraph(Language::En, "Ω")],
        1,
    );
    let mut d = Domain::default();
    assert_eq!(run(&i, &d).unwrap_err(), Error::Unbreakable);
    i.blocks = vec![fixed(1, 6), fixed(1, 6)];
    let fit = run(&i, &d).unwrap();
    for axis in [
        Axis::fixed(9000, 10000),
        Axis {
            first: 10000,
            last: 9900,
            step: 1,
            denominator: 10000,
        },
        Axis {
            first: 100,
            last: 101,
            step: 0,
            denominator: 100,
        },
        Axis::fixed(0, 0),
    ] {
        d.hz_scale = axis;
        assert_eq!(
            run(&i, &d).unwrap_err(),
            verify(&i, &d, &fit, &mut fuel()).unwrap_err()
        );
    }
    let d = Domain::default();
    i.design.spread.page_width = Sp(0);
    assert_eq!(
        run(&i, &d).unwrap_err(),
        verify(&i, &d, &fit, &mut fuel()).unwrap_err()
    );
    i.design.spread.page_width = Sp(100);
    i.language = Language::Ar;
    assert_eq!(
        run(&i, &d).unwrap_err(),
        verify(&i, &d, &fit, &mut fuel()).unwrap_err()
    );
}
#[test]
fn m15_exact_excess_m16_blanks_m17_distinct_raw_pins() {
    let mut i = base(Sp(100), Sp(10), Sp(4), vec![fixed(1, 6), fixed(1, 6)], 1);
    let d = Domain::default();
    let fit = run(&i, &d).unwrap();
    verify(&i, &d, &fit, &mut fuel()).unwrap();
    let Fit::TooFull { witness, .. } = &fit else {
        panic!()
    };
    assert_eq!(witness.required_reduction_sp, 2);
    assert_eq!(witness.cases, [("default".into(), 12)]);
    let opt = Sha256::digest(fit.optimum().as_bytes());
    let inf = Sha256::digest(fit.infeasibility().unwrap().as_bytes());
    assert_ne!(inf, opt);
    assert_ne!(inf, witness.table_digest);
    let reused = fit.layout().replace(&opt.to_string(), &inf.to_string());
    assert!(LayoutDocument::from_json_verified(&reused, &mut fuel()).is_err());
    i.blocks[1] = fixed(1, 4);
    assert_eq!(run(&i, &d).unwrap().frame().pages.len(), 1);
    i.target = 2;
    let result = run(&i, &d).unwrap();
    assert_eq!(result.frame().pages.len(), 2);
    i.blocks.pop();
    assert_eq!(run(&i, &d).unwrap_err(), Error::SurplusTarget);
    i.policy.allow_blanks = true;
    let result = run(&i, &d).unwrap();
    assert_eq!(
        result
            .frame()
            .pages
            .iter()
            .filter(|p| p.used == Sp::ZERO)
            .count(),
        1
    );
    verify(&i, &d, &result, &mut fuel()).unwrap();
}
#[test]
fn d02_interior_and_d03_one_sided_lattices() {
    let mut i = base(
        Sp(100),
        Sp(10),
        Sp(4),
        vec![paragraph(Language::En, "Ω"), paragraph(Language::En, "¤")],
        1,
    );
    let mut d = Domain {
        hz_scale: Axis {
            first: 9500,
            last: 10000,
            step: 1,
            denominator: 10000,
        },
        ..Default::default()
    };
    let fit = run(&i, &d).unwrap();
    assert_eq!(fit.frame().selected.setting.hz_scale, 9950);
    assert_eq!(fit.frame().rows.len(), 501);
    assert_eq!(fit.frame().selected.total_cost, 250);
    verify(&i, &d, &fit, &mut fuel()).unwrap();
    i.blocks.remove(0);
    d.hz_scale = Axis {
        first: 101,
        last: 103,
        step: 1,
        denominator: 100,
    };
    d.tracking = Axis {
        first: 10,
        last: 20,
        step: 8,
        denominator: 1000,
    };
    d.leading = Axis {
        first: 110,
        last: 115,
        step: 3,
        denominator: 100,
    };
    let fit = run(&i, &d).unwrap();
    assert_eq!(fit.frame().rows.len(), 27);
    assert_eq!(
        fit.frame().selected.setting,
        Setting {
            hz_scale: 101,
            tracking: 10,
            leading: 110
        }
    );
    verify(&i, &d, &fit, &mut fuel()).unwrap();
}
#[test]
fn d04_integral_wire_numbers_d05_pending_optimum() {
    let i = base(Sp(10), Sp(10), Sp(1), vec![fixed(1, 1)], 1);
    let fit = run(&i, &Domain::default()).unwrap();
    let json = fit.layout();
    for (token, n) in [
        ("1.0", 1),
        ("1e0", 1),
        ("-0", 0),
        ("9007199254740993.0", 9007199254740993),
    ] {
        let alt = json.replace("\"generation\":1", &format!("\"generation\":{token}"));
        assert_ne!(alt, json);
        assert_eq!(
            LayoutDocument::from_json_verified(&alt, &mut fuel())
                .unwrap()
                .generation,
            n
        );
    }
    for token in ["1.00000000000000001", "18446744073709551616"] {
        let alt = json.replace("\"generation\":1", &format!("\"generation\":{token}"));
        assert!(LayoutDocument::from_json_verified(&alt, &mut fuel()).is_err());
    }
    let mut doc = LayoutDocument::from_json_verified(json, &mut fuel()).unwrap();
    doc.freshness = weavon_flow::Freshness::Pending;
    doc.optimum_certificate_digest_sha256 = None;
    assert!(doc.verify_semantics().is_err());
}

#[test]
fn detached_replay_rejects_broken_or_truncated_inventories() {
    let i = base(Sp(100), Sp(10), Sp(4), vec![fixed(1, 6), fixed(1, 6)], 1);
    let d = Domain::default();
    let fit = run(&i, &d).unwrap();
    let table = fit.frame().domain_bytes(&mut fuel()).unwrap();
    let inv = measure_domain(
        &i,
        &d,
        &mut Font,
        &mut labels(&mut Font, i.language),
        &mut fuel(),
    )
    .unwrap();
    let files = Detached {
        source: &i.source,
        frame: &fit.frame().bytes,
        table: &table,
        layout: fit.layout(),
        optimum: fit.optimum(),
        infeasibility: fit.infeasibility(),
    };
    replay_detached(&inv, files, &mut fuel()).unwrap();
    for end in 0..table.len() {
        assert!(
            replay_detached(
                &inv,
                Detached {
                    table: &table[..end],
                    ..files
                },
                &mut fuel()
            )
            .is_err()
        );
    }
    for k in 0..table.len() {
        let mut bytes = table.clone();
        bytes[k] ^= 0x80;
        assert!(
            replay_detached(
                &inv,
                Detached {
                    table: &bytes,
                    ..files
                },
                &mut fuel()
            )
            .is_err()
        );
    }
    for bad in [
        Detached {
            infeasibility: None,
            ..files
        },
        Detached {
            frame: &[],
            ..files
        },
        Detached {
            source: b"another tree",
            ..files
        },
        Detached {
            optimum: fit.infeasibility().unwrap(),
            ..files
        },
    ] {
        assert!(replay_detached(&inv, bad, &mut fuel()).is_err());
    }
}
#[test]
fn impossible_wording_has_no_finite_height_proof() {
    let mut i = base(Sp(100), Sp(10), Sp(6), vec![slot("s"), fixed(1, 6)], 1);
    i.candidates = vec![
        wording("s", 0, "Ω", Language::En, 0),
        wording("s", 1, "A", Language::En, 1),
    ];
    assert_eq!(
        run(&i, &Domain::default()).unwrap_err(),
        Error::IncompleteDomain
    );
    i.target = 2;
    let fit = run(&i, &Domain::default()).unwrap();
    assert_eq!(
        fit.frame().selected.choices,
        [i.candidates[1].choice.clone()]
    );
}
