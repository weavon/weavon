//! The DOT and D2 layout benchmark: ten graphs, with limits on the edge
//! crossings, the edges that run through a node and the node overlaps.
//!
//! Run with `--nocapture` to see one line for each graph.

#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "a test fails through a panic"
)]

mod support;

use support::metrics::{self, Geometry, Rect};
use weavon::diagrams::{DiagramOptions, render_diagram_svg};

struct Case {
    name: &'static str,
    kind: &'static str,
    source: &'static str,
    /// The largest number of crossings.
    crossings: usize,
}

/// The crossings of the ten graphs in the layout that tried one start order.
const CROSSINGS_BEFORE: usize = 9;

const CASES: &[Case] = &[
    Case {
        name: "dot-build-pipeline",
        kind: "dot",
        source: "digraph build {\n  fetch -> parse; fetch -> cache; parse -> lower; parse -> lint;\n  cache -> link; lower -> optimize; lint -> report; optimize -> codegen;\n  codegen -> link; link -> sign; report -> publish; sign -> publish; fetch -> publish;\n}",
        crossings: 0,
    },
    Case {
        name: "dot-bipartite",
        kind: "dot",
        source: "digraph {\n  a -> z; b -> y; c -> x; d -> w; e -> v;\n  a -> y; b -> x; c -> w; d -> v;\n  z -> p; y -> p; x -> q; w -> q; v -> r;\n}",
        crossings: 0,
    },
    Case {
        name: "dot-clusters",
        kind: "dot",
        source: "digraph {\n  rankdir=LR;\n  subgraph cluster_web { label=\"Web\"; ui; assets; }\n  subgraph cluster_api { label=\"API\"; auth; orders; billing; }\n  subgraph cluster_data { label=\"Data\"; users [shape=cylinder]; ledger [shape=cylinder]; queue; }\n  ui -> auth; ui -> orders; assets -> orders; auth -> users; orders -> queue;\n  orders -> ledger; billing -> ledger; queue -> billing [label=\"invoice\"];\n}",
        crossings: 0,
    },
    Case {
        name: "dot-state-cycle",
        kind: "dot",
        source: "digraph {\n  rankdir=LR; node [shape=box];\n  idle -> connecting; connecting -> online; online -> syncing; syncing -> online;\n  online -> offline; offline -> connecting; syncing -> failed; failed -> idle;\n  connecting -> failed;\n}",
        crossings: 0,
    },
    Case {
        name: "dot-long-edges",
        kind: "dot",
        source: "digraph {\n  root -> a1; a1 -> a2; a2 -> a3; a3 -> a4; a4 -> sink;\n  root -> b1; b1 -> b2; b2 -> sink; root -> c1; c1 -> sink; root -> sink;\n  a1 -> b2; b1 -> a4;\n}",
        crossings: 1,
    },
    Case {
        name: "dot-dense-dag",
        kind: "dot",
        source: "digraph {\n  n0 -> n3; n0 -> n4; n1 -> n3; n1 -> n5; n2 -> n4; n2 -> n6; n3 -> n7; n3 -> n8;\n  n4 -> n8; n4 -> n9; n5 -> n7; n5 -> n10; n6 -> n9; n6 -> n10; n7 -> n11; n8 -> n11;\n  n8 -> n12; n9 -> n12; n10 -> n13; n7 -> n13; n11 -> n14; n12 -> n14; n13 -> n14; n0 -> n14;\n}",
        crossings: 6,
    },
    Case {
        name: "dot-two-parts",
        kind: "dot",
        source: "graph {\n  a -- b; b -- c; c -- a; a -- d; d -- c; c -- c;\n  x -- y; y -- z; x -- z; y -- w; x -- y; w -- z;\n}",
        crossings: 0,
    },
    Case {
        name: "d2-services",
        kind: "d2",
        source: "client: Browser\nedge: Edge {\n  cdn: CDN\n  waf: Firewall\n}\ncore: Core {\n  gateway: Gateway\n  search: Search\n  catalog: Catalog\n}\nstore: Storage {\n  index: Index\n  db: Database {\n    shape: cylinder\n  }\n}\nclient -> edge.cdn\nclient -> edge.waf\nedge.waf -> core.gateway: HTTPS\ncore.gateway -> core.search\ncore.gateway -> core.catalog\ncore.search -> store.index\ncore.catalog -> store.db\ncore.catalog -> store.index\n",
        crossings: 0,
    },
    Case {
        name: "d2-etl",
        kind: "d2",
        source: "direction: right\ncrm -> extract\nerp -> extract\nlogs -> stream\nextract -> stage\nstream -> stage\nstage -> clean -> model -> marts\nstream -> alerts\nmarts -> dashboards\nmarts -> exports\nmodel -> alerts: drift\ncrm -> exports: raw\n",
        crossings: 0,
    },
    Case {
        name: "d2-fan",
        kind: "d2",
        source: "hub -> s1\nhub -> s2\nhub -> s3\nhub -> s4\nhub -> s5\ns1 -> t2\ns2 -> t1\ns3 -> t3\ns4 -> t5\ns5 -> t4\nt1 -> done\nt2 -> done\nt3 -> done\nt4 -> done\nt5 -> done\nhub -> done\n",
        crossings: 0,
    },
];

/// Whether the segment `a`-`b` enters the middle 70% of `rect`, which is
/// also inside an ellipse of that size.
fn enters(a: (f64, f64), b: (f64, f64), rect: Rect) -> bool {
    let inset = (rect.width * 0.15, rect.height * 0.15);
    let (x0, y0) = (rect.x + inset.0, rect.y + inset.1);
    let (x1, y1) = (
        rect.x + rect.width - inset.0,
        rect.y + rect.height - inset.1,
    );
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let (mut low, mut high) = (0.0_f64, 1.0_f64);
    for (p, q) in [
        (-dx, a.0 - x0),
        (dx, x1 - a.0),
        (-dy, a.1 - y0),
        (dy, y1 - a.1),
    ] {
        if p.abs() < 1e-9 {
            if q < 0.0 {
                return false;
            }
        } else if p < 0.0 {
            low = low.max(q / p);
        } else {
            high = high.min(q / p);
        }
    }
    low < high
}

/// The pairs of an edge and a node where the edge runs through the node.
fn edges_through_nodes(geometry: &Geometry) -> usize {
    geometry
        .edges
        .iter()
        .map(|edge| {
            geometry
                .boxes
                .iter()
                .filter(|rect| edge.windows(2).any(|pair| enters(pair[0], pair[1], **rect)))
                .count()
        })
        .sum()
}

#[test]
fn diagrams_mermaid_and_layout_ten_graph_benchmark() {
    let options = DiagramOptions::default();
    let mut total = 0;
    for case in CASES {
        let svg = render_diagram_svg(case.kind, case.source, &options)
            .unwrap_or_else(|error| panic!("{}: {error}", case.name));
        let measured = metrics::of(&svg);
        let through = edges_through_nodes(&metrics::geometry(&svg));
        println!(
            "{:<20} nodes={:<3} edges={:<3} overlaps={} crossings={} through={} bends={} length={:.0} size={:.0}x{:.0}",
            case.name,
            measured.boxes,
            measured.edges,
            measured.box_overlaps,
            measured.crossings,
            through,
            measured.bends,
            measured.edge_length,
            measured.width,
            measured.height,
        );
        assert_eq!(measured.box_overlaps, 0, "{}", case.name);
        assert_eq!(through, 0, "{}", case.name);
        assert!(measured.crossings <= case.crossings, "{}", case.name);
        total += measured.crossings;
        if let Ok(folder) = std::env::var("WEAVON_DIAGRAM_OUT") {
            std::fs::write(format!("{folder}/{}.svg", case.name), &svg).expect("write the SVG");
        }
    }
    assert!(
        total < CROSSINGS_BEFORE,
        "{total} crossings, and the layout with one start order had {CROSSINGS_BEFORE}"
    );
}
