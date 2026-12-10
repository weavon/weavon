use super::*;
use crate::link;

fn steps(src: &[S], filtered: &[S]) -> usize {
    let fixture = source(src);
    let filtered = tree(filtered);
    link(&fixture.built.scene, &filtered, u64::MAX).steps
}

fn words(keys: impl IntoIterator<Item = String>) -> Vec<S> {
    keys.into_iter().map(|k| p(&k)).collect()
}

fn check_scaling(name: &str, sizes: [usize; 4], make: impl Fn(usize) -> (Vec<S>, Vec<S>)) {
    let counts: Vec<usize> = sizes
        .iter()
        .map(|&n| {
            let (src, filtered) = make(n);
            steps(&src, &filtered)
        })
        .collect();
    for pair in counts.windows(2) {
        let ratio = pair[1] as f64 / pair[0] as f64;
        assert!(ratio <= 5.0, "{name}: steps {counts:?}, ratio {ratio:.2}");
    }
    eprintln!("{name}: sizes {sizes:?} steps {counts:?}");
}

type Make = fn(usize) -> (Vec<S>, Vec<S>);

fn half_removed(n: usize) -> (Vec<S>, Vec<S>) {
    (
        words((0..n).map(|i| format!("w{i}"))),
        words((0..n).step_by(2).map(|i| format!("w{i}"))),
    )
}

fn all_changed(n: usize) -> (Vec<S>, Vec<S>) {
    (
        words((0..n).map(|i| format!("w{i}"))),
        words((n..2 * n).map(|i| format!("w{i}"))),
    )
}

fn alternating(n: usize) -> (Vec<S>, Vec<S>) {
    (
        words((0..n).map(|i| format!("w{}", i % 2))),
        words((1..n).map(|i| format!("w{}", i % 2))),
    )
}

fn first_and_last(n: usize) -> (Vec<S>, Vec<S>) {
    let mut tree: Vec<String> = vec!["first".into()];
    tree.extend((1..n - 1).map(|i| format!("w{i}")));
    tree.push("last".into());
    (words((0..n).map(|i| format!("w{i}"))), words(tree))
}

fn reviewer(n: usize) -> (Vec<S>, Vec<S>) {
    let k = n / 2;
    let mut src = Vec::new();
    for i in 0..k {
        src.push(format!("u{}", i + 1));
        src.push(format!("u{i}"));
    }
    src.push(format!("u{k}"));
    let mut tree = vec!["S0".to_string()];
    tree.extend((0..=k).map(|i| format!("u{i}")));
    tree.push("Send".into());
    (words(src), words(tree))
}

fn join_fanin(n: usize) -> (Vec<S>, Vec<S>) {
    let mut src = vec![p("AnchorStart")];
    src.extend((0..n).map(|i| p(&format!("tok{i}"))));
    src.push(p("AnchorEnd"));
    let joined: Vec<String> = (0..n).map(|i| format!("tok{i}")).collect();
    let tree = vec![p("AnchorStart"), p(&joined.join(" ")), p("AnchorEnd")];
    (src, tree)
}

fn join_fanout(n: usize) -> (Vec<S>, Vec<S>) {
    let all: Vec<String> = (0..n).map(|i| format!("tok{i}")).collect();
    let all = all.join(" ");
    let src = vec![
        p("AnchorStart"),
        p(&format!("{all} uniqA")),
        p(&format!("{all} uniqB")),
        p("AnchorEnd"),
    ];
    let mut tree = vec![p("AnchorStart")];
    tree.extend((0..n).map(|i| p(&format!("tok{i}"))));
    tree.push(p("AnchorEnd"));
    (src, tree)
}

const INPUTS: [(&str, Make); 7] = [
    ("half_removed", half_removed),
    ("all_changed", all_changed),
    ("alternating", alternating),
    ("first_and_last", first_and_last),
    ("reviewer", reviewer),
    ("join_fanin", join_fanin),
    ("join_fanout", join_fanout),
];

#[test]
fn each_input_scales_linearly() {
    for (name, make) in INPUTS {
        check_scaling(name, [250, 1000, 4000, 16000], make);
    }
}

/// Run with `WEAVON_ALIGN_BENCH=<input>:<blocks> cargo test --release -p weavon-align --lib bench -- --nocapture`.
/// The input `all` times each input of `INPUTS`.
#[test]
fn bench() {
    let Ok(spec) = std::env::var("WEAVON_ALIGN_BENCH") else {
        return;
    };
    let (only, blocks) = spec.split_once(':').unwrap();
    let blocks: usize = blocks.parse().unwrap();
    for (name, make) in INPUTS
        .into_iter()
        .filter(|(n, _)| only == "all" || *n == only)
    {
        let (src, filtered) = make(blocks);
        let fixture = source(&src);
        let tree = tree(&filtered);
        let mut times = Vec::new();
        let mut steps = 0;
        for _ in 0..5 {
            let start = std::time::Instant::now();
            let linked = link(&fixture.built.scene, &tree, u64::MAX);
            times.push(start.elapsed());
            steps = linked.steps;
        }
        times.sort();
        eprintln!(
            "BENCH {name} source {} tree {} median_ms {:.1} min_ms {:.1} max_ms {:.1} steps {steps}",
            src.len(),
            filtered.len(),
            times[2].as_secs_f64() * 1e3,
            times[0].as_secs_f64() * 1e3,
            times[4].as_secs_f64() * 1e3,
        );
    }
}

#[test]
fn the_join_of_many_sources_takes_the_last_one() {
    let mut src = vec![p("AnchorStart")];
    src.extend((0..50).map(|i| p(&format!("tok{i}"))));
    src.push(p("AnchorEnd"));
    let joined: Vec<String> = (0..50).map(|i| format!("tok{i}")).collect();
    let rows = run(
        &src,
        &[p("AnchorStart"), p(&joined.join(" ")), p("AnchorEnd")],
    );
    assert_eq!((rows[1].kind, rows[1].fmt.as_str()), ("Edited", "tok49"));
}

#[test]
fn a_token_in_each_source_costs_no_more_steps() {
    check_scaling("shared_token", [100, 400, 1600, 6400], |n| {
        (
            words((0..n).map(|i| format!("shared w{i}"))),
            words((0..=n).map(|i| format!("shared v{i}"))),
        )
    });
}
