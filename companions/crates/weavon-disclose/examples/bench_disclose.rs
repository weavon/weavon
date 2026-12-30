mod support;
use std::{env, time::Instant};
use support::*;
use weavon_disclose::*;
use weavon_proof_check::wire;

fn main() {
    let p: u32 = env::args().nth(1).unwrap_or("1".into()).parse().unwrap();
    assert!(matches!(p, 1 | 10));
    let runs: usize = env::args().nth(2).map_or(1, |n| n.parse().unwrap());
    assert!(runs > 0);
    for _ in 0..runs {
        run(p);
    }
}

fn run(p: u32) {
    let f = &mut budget();
    let class = Capacity::new(p, f).unwrap();
    let n = class.units() as usize;
    let words = p as usize * 40;
    let visible = word("Approved");
    let mut units = vec![word("withheld"); n];
    units[..words / 2].fill(visible);
    units[n - words / 2..].fill(visible);
    let mut steps = vec![ObservedStep::Visible(visible); words];
    steps.insert(words / 2, ObservedStep::Mask(MaskId("m_1")));
    let output = pin(p);
    let file = ObservedRelease {
        output,
        steps: &steps,
    };
    let handle = registered();
    let plan = ApprovedPlan {
        visible: &[0..words / 2, n - words / 2..n],
        masks: &[MaskId("m_1")],
        handle: &handle,
        output,
    };
    let mut entropy = FixtureEntropy(421);
    let mut stamps = Vec::with_capacity(10);
    let mut lap = |f: &Fuel| stamps.push((Instant::now(), f.steps_left(), f.bytes_left()));
    lap(f);
    let tree = commit(&units, class, &mut entropy, f).unwrap();
    lap(f);
    let path = open(&tree, &plan, f).unwrap();
    lap(f);
    let approved = path.statement(f).unwrap();
    lap(f);
    let frame = encode_frame(&path, f).unwrap();
    lap(f);
    let accepted = release(&frame, &file, approved, None, f).unwrap();
    lap(f);
    let cert = emit_certificate(&accepted, info(), f).unwrap();
    lap(f);
    let replay = wire::replay_certificate(&cert, f).unwrap();
    lap(f);
    let decoded = decode_frame(&frame, f).unwrap();
    lap(f);
    let checked = check_decoded(decoded, &file, f).unwrap();
    lap(f);
    assert_eq!(replay, CheckerResult::Verified);
    assert_eq!(checked.public_words(), words as u64);
    assert_eq!(checked.root(), tree.commitment().root);
    assert_eq!(checked.path(), &path);
    assert_eq!(checked.mask_ids().count(), 1);
    assert_eq!(frame.len(), p as usize * 65536);
    assert_eq!(f.depth(), 0);
    println!(
        "p={p} pages={p} units={n} words={words} masks=1 leaves={} siblings={} frame={} payload={} cert={} result={replay:?} root={}",
        class.leaves(),
        path.siblings().len(),
        frame.len(),
        u32::from_be_bytes(frame[8..12].try_into().unwrap()),
        cert.len(),
        checked.root()
    );
    for (i, name) in [
        "commit",
        "open",
        "approve",
        "encode",
        "release",
        "emit",
        "replay",
        "decode",
        "check",
        "total",
        "check_path",
    ]
    .iter()
    .enumerate()
    {
        let (a, b) = match i {
            9 => (stamps[0], stamps[7]),
            10 => (stamps[7], stamps[9]),
            _ => (stamps[i], stamps[i + 1]),
        };
        println!(
            "{name} ns={} steps={} bytes={}",
            b.0.duration_since(a.0).as_nanos(),
            a.1 - b.1,
            a.2 - b.2
        );
    }
}
