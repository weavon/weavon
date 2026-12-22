//! The Mermaid chart types, and the DOT and D2 layout benchmark: ten graphs
//! with limits on the edge crossings, the edges that run through a node and
//! the node overlaps.
//!
//! Run with `--nocapture` to see one line for each graph. Set
//! `WEAVON_DIAGRAM_OUT` to a folder to get each drawing as a file.

#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "a test fails through a panic"
)]

#[path = "diagrams_checks.rs"]
mod checks;
mod support;

use std::time::{Duration, Instant};

use checks::{Rng, assert_has_texts, assert_texts_apart, document, draw, fuzz};

use support::metrics::{self, Geometry, Rect};
use weavon::Context;
use weavon::diagrams::{DiagramOptions, expand_diagrams, render_diagram_svg};

/// A Mermaid source with the texts that its drawing must have.
struct Chart {
    name: &'static str,
    source: &'static str,
    texts: &'static [&'static str],
}

/// Two or more sources for each chart type.
const CHARTS: &[Chart] = &[
    Chart {
        name: "pie-build-time",
        source: r##"pie showData
  title Where the build time goes
  "Compile" : 42.96
  "Test" : 50.05
  "Lint" : 10.01
  "Docs" : 5
  "Sign" : 2
  "Upload" : 1.2
"##,
        texts: &["Where the build time goes", "Compile [42.96]", "45%", "1%"],
    },
    Chart {
        name: "pie-one-slice",
        source: r##"pie title One
  "All" : 3
  "None" : 0
"##,
        texts: &["100%", "None"],
    },
    Chart {
        name: "quadrant-campaigns",
        source: r##"quadrantChart
  title Reach and engagement of campaigns
  x-axis Low Reach --> High Reach
  y-axis Low Engagement --> High Engagement
  quadrant-1 We should expand
  quadrant-2 Need to promote
  quadrant-3 Re-evaluate
  quadrant-4 May be improved
  Campaign A: [0.3, 0.6]
  Campaign B: [0.45, 0.23]
  Campaign C: [0.57, 0.69] radius: 12, color: #ff3300, stroke-color: #000000, stroke-width: 2px
  Campaign D:::hot: [0.78, 0.34]
  Campaign E: [0.40, 0.34]
  Campaign F: [0.42, 0.36]
  Edge: [0.98, 0.98]
  classDef hot color: #109060, radius: 9
"##,
        texts: &[
            "Low Reach",
            "High Engagement",
            "Need to promote",
            "Campaign C",
            "Edge",
        ],
    },
    Chart {
        name: "quadrant-names",
        source: r##"quadrantChart
  x-axis Urgent
  quadrant-1 Do
  quadrant-2 Plan
  quadrant-3 Drop
  quadrant-4 Delegate
"##,
        texts: &["Urgent", "Delegate"],
    },
    Chart {
        name: "xychart-sales",
        source: r##"xychart-beta
  title "Sales revenue"
  x-axis [jan, feb, mar, apr, may, jun, jul, aug, sep, oct, nov, dec]
  y-axis "Revenue (in $)" 4000 --> 11000
  bar [5000, 6000, 7500, 8200, 9500, 10500, 11000, 10200, 9200, 8500, 7000, 6000]
  line [5000, 6000, 7500, 8200, 9500, 10500, 11000, 10200, 9200, 8500, 7000, 6000]
"##,
        texts: &["Sales revenue", "Revenue (in $)", "jan", "dec", "10000"],
    },
    Chart {
        name: "xychart-two-teams",
        source: r##"xychart
  title "Two teams"
  x-axis "Quarter" ["Q1 of the year", "Q2", Q3, Q4]
  y-axis "Change"
  bar "North" [12, -5, 8.5, 20]
  bar "South" [7, 11, -3, 15]
  line "Target" [10, 10, 12, 14]
"##,
        texts: &["North", "Target", "Q1 of the year", "-5", "Quarter"],
    },
    Chart {
        name: "xychart-horizontal",
        source: r##"---
config:
  xyChart:
    showDataLabel: true
---
xychart-beta horizontal
  title "Languages"
  x-axis "Language" [Rust, Haskell, "Type Script", C]
  y-axis "Files" 0 --> 100
  bar [90, 45, 70, 12]
"##,
        texts: &["Type Script", "Files", "90"],
    },
    Chart {
        name: "xychart-number-axis",
        source: r##"xychart-beta
  x-axis "Time (s)" 0 --> 10
  y-axis "Signal"
  line [0.1, 0.35, 0.2, 0.8, 0.65, 0.9, 1.2, 1.1]
"##,
        texts: &["Time (s)", "Signal", "10", "0.5"],
    },
    Chart {
        name: "timeline-social",
        source: r##"timeline
  title History of Social Media Platform
  2002 : LinkedIn
  2004 : Facebook : Google
  2005 : YouTube
  2006 : Twitter
       : A long event text that needs more than one line in its card
"##,
        texts: &["2004", "Facebook", "Google", "more than one"],
    },
    Chart {
        name: "timeline-sections",
        source: r##"timeline
  title Industrial Revolution
  section 17th-20th century
    Industry 1.0 : Machinery, Water power, Steam <br>power
    Industry 2.0 : Electricity, Internal combustion engine, Mass production
    Industry 3.0 : Electronics, Computers, Automation
  section 21st century
    Industry 4.0 : Internet, Robotics, Internet of Things : 10:30 start
    Industry 5.0 : Artificial intelligence, Big data, 3D printing
"##,
        texts: &[
            "17th-20th century",
            "Industry 4.0",
            "10:30 start",
            "3D printing",
        ],
    },
    Chart {
        name: "c4-context",
        source: r##"C4Context
  title System Context diagram for Internet Banking System
  Enterprise_Boundary(b0, "BankBoundary0") {
    Person(customerA, "Banking Customer A", "A customer of the bank, with personal bank accounts.")
    Person_Ext(customerC, "Banking Customer C", "desc")
    System(SystemAA, "Internet Banking System", "Allows customers to view information about their bank accounts, and make payments.")
    Enterprise_Boundary(b1, "BankBoundary") {
      SystemDb_Ext(SystemE, "Mainframe Banking System", "Stores all of the core banking information about customers, accounts, transactions, etc.")
      SystemQueue(SystemF, "Banking System F Queue", "A system of the bank.")
    }
  }
  System_Ext(SystemC, "E-mail system", "The internal Microsoft Exchange e-mail system.")
  BiRel(customerA, SystemAA, "Uses")
  Rel(customerC, SystemAA, "Uses")
  BiRel(SystemAA, SystemE, "Uses")
  Rel(SystemAA, SystemC, "Sends e-mails", "SMTP")
  Rel(SystemC, customerA, "Sends e-mails to")
  Rel(SystemAA, SystemF, "Queues")
  UpdateElementStyle(customerA, $fontColor="yellow", $bgColor="#803030", $borderColor="red")
  UpdateLayoutConfig($c4ShapeInRow="3", $c4BoundaryInRow="1")
"##,
        texts: &[
            "Banking Customer A",
            "[External System]",
            "BankBoundary0 [Enterprise]",
            "Sends e-mails",
            "[SMTP]",
        ],
    },
    Chart {
        name: "c4-container",
        source: r##"C4Container
  title Container diagram for the shop
  Person(user, "Shopper", "Buys goods")
  System_Boundary(shop, "Shop") {
    Container(web, "Web App", "TypeScript, React", "Shows the catalog")
    Container(api, "API", "Rust, Axum", "Serves JSON over HTTP")
    ContainerDb(db, "Database", "PostgreSQL", "Stores orders")
    ContainerQueue(bus, "Events", "Kafka", "Order events")
  }
  Rel(user, web, "Uses", "HTTPS")
  Rel(web, api, "Calls", "JSON")
  Rel(api, db, "Reads and writes", "SQL")
  Rel(api, bus, "Publishes")
"##,
        texts: &["[Container: PostgreSQL]", "Shop [System]", "Publishes"],
    },
    Chart {
        name: "c4-deployment",
        source: r##"C4Deployment
  title Deployment
  Deployment_Node(mob, "Customer's device", "iOS or Android") {
    Container(mobile, "Mobile App", "Kotlin", "Limited functions")
  }
  Deployment_Node(dc, "Data center", "Ubuntu") {
    Deployment_Node(t, "Tomcat", "Tomcat 9") {
      Container(api, "API Application", "Java", "Serves the bank")
    }
  }
  Component(x, "Signin Controller", "MVC", "Signs in")
  Rel_U(api, mobile, "Pushes", "TLS")
  Rel(api, x, "Has")
"##,
        texts: &["Data center [Ubuntu]", "[Component: MVC]", "Pushes"],
    },
    Chart {
        name: "git-graph",
        source: r##"gitGraph
  commit id: "init"
  commit
  branch develop
  checkout develop
  commit id: "feature work" tag: "rc.1"
  commit type: HIGHLIGHT id: "big"
  checkout main
  commit type: REVERSE id: "revert"
  merge develop tag: "v1.0.0" id: "release"
  branch hotfix order: 3
  commit id: "patch"
  checkout develop
  cherry-pick id: "patch"
  commit id: "a longer commit message that wraps"
  checkout main
  merge hotfix
"##,
        texts: &[
            "main",
            "hotfix",
            "feature work",
            "v1.0.0",
            "cherry-pick:patch",
        ],
    },
    Chart {
        name: "git-graph-top-down",
        source: r##"gitGraph TB:
  commit id: "init"
  commit
  branch develop
  checkout develop
  commit id: "feature work" tag: "rc.1"
  commit type: HIGHLIGHT id: "big"
  checkout main
  commit type: REVERSE id: "revert"
  merge develop tag: "v1.0.0" id: "release"
  branch hotfix order: 3
  commit id: "patch"
  checkout develop
  cherry-pick id: "patch"
  commit id: "a longer commit message that wraps"
  checkout main
  merge hotfix
"##,
        texts: &["develop", "release"],
    },
    Chart {
        name: "git-graph-bottom-up",
        source: r##"gitGraph BT:
  commit id: "init"
  commit
  branch develop
  checkout develop
  commit id: "feature work" tag: "rc.1"
  commit type: HIGHLIGHT id: "big"
  checkout main
  commit type: REVERSE id: "revert"
  merge develop tag: "v1.0.0" id: "release"
  branch hotfix order: 3
  commit id: "patch"
  checkout develop
  cherry-pick id: "patch"
  commit id: "a longer commit message that wraps"
  checkout main
  merge hotfix
"##,
        texts: &["develop", "release"],
    },
    Chart {
        name: "mindmap-shapes",
        source: r##"mindmap
  root((mindmap))
    Origins
      Long history
      ::icon(fa fa-book)
      Popularisation
        British popular psychology author Tony Buzan
    Research
      On effectiveness<br/>and features
      On Automatic creation
        Uses
            Creative techniques
            Strategic planning
            Argument mapping
    Tools
      id1[Pen and paper]
      id2{{Mermaid}}
      id3)Cloud(
      id4))Bang((
"##,
        texts: &[
            "mindmap",
            "Origins",
            "Argument mapping",
            "Pen and paper",
            "Cloud",
        ],
    },
    Chart {
        name: "mindmap-root",
        source: r##"mindmap
Only root
"##,
        texts: &["Only root"],
    },
    Chart {
        name: "sankey-energy",
        source: r##"sankey-beta

%% source,target,value
Agricultural 'waste',Bio-conversion,124.729
Bio-conversion,Liquid,0.597
Bio-conversion,Losses,26.862
Bio-conversion,Solid,280.322
Bio-conversion,Gas,81.144
Biofuel imports,Liquid,35
Biomass imports,Solid,35
Coal imports,Coal,11.606
Coal reserves,Coal,63.965
Coal,Solid,75.571
District heating,Industry,10.639
District heating,"Heating and cooling, commercial",22.505
District heating,"Heating and cooling, homes",46.184
Solid,District heating,79.328
Solid,Industry,46.477
Gas,Losses,1.401
Gas,Industry,48.58
Liquid,Industry,35.6
"##,
        texts: &[
            "Bio-conversion",
            "388.925",
            "Heating and cooling,",
            "Losses",
        ],
    },
    Chart {
        name: "sankey-costs",
        source: r##"sankey
Revenue,Costs,60
Revenue,Profit,40
Costs,Staff,45
Costs,Rent,15
"##,
        texts: &["Revenue", "Rent", "15"],
    },
    Chart {
        name: "sankey-small-flows",
        source: r##"sankey-beta
A long source name here,T1,1000
A long source name here,A very small target number one,1
A long source name here,A very small target number two,1
A long source name here,A very small target number three,1
A long source name here,A very small target number four,1
A long source name here,A very small target number five with text,1
"##,
        texts: &["T1", "number five"],
    },
];

struct Case {
    name: &'static str,
    kind: &'static str,
    source: &'static str,
    /// The largest number of crossings.
    crossings: usize,
}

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

/// Whether the segment `a`-`b` enters the middle of `rect`, which is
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

#[test]
fn diagrams_mermaid_and_layout_draws_each_chart_type() {
    for chart in CHARTS {
        let svg = draw(chart.name, "mermaid", chart.source);
        assert_has_texts(chart.name, &svg, chart.texts);
        assert_texts_apart(chart.name, &svg);
    }
}

#[test]
fn diagrams_mermaid_and_layout_each_c4_label_is_on_its_line() {
    let labels = [
        "Uses",
        "Calls",
        "Reads and writes",
        "Publishes",
        "Pushes",
        "Has",
    ];
    let mut found = 0;
    for chart in CHARTS.iter().filter(|chart| chart.name.starts_with("c4-")) {
        let svg = draw(chart.name, "mermaid", chart.source);
        let edges = metrics::geometry(&svg).edges;
        for text in checks::texts(&svg) {
            if !labels.contains(&text.content.as_str()) {
                continue;
            }
            let rect = Rect {
                x: text.left,
                y: text.top,
                width: text.right - text.left,
                height: 2.0 * (text.bottom - text.top),
            };
            let mut segments = edges.iter().flat_map(|edge| edge.windows(2));
            let on_line = segments.any(|pair| enters(pair[0], pair[1], rect));
            assert!(on_line, "{}: {}", chart.name, text.content);
            found += 1;
        }
    }
    assert_eq!(found, 9);
}

/// The number of elements with a name.
fn count(svg: &str, element: &str) -> usize {
    svg.matches(&format!("<{element} ")).count()
}

#[test]
fn diagrams_mermaid_and_layout_draws_one_mark_for_each_value() {
    let pie = draw(
        "pie-marks",
        "mermaid",
        "pie\n  \"a\" : 1\n  \"b\" : 2\n  \"c\" : 3\n",
    );
    assert_eq!(count(&pie, "path"), 3, "{pie}");
    let flows = "sankey\nA,B,2\nA,C,1\nB,D,2\n";
    let sankey = draw("sankey-marks", "mermaid", flows);
    assert_eq!((count(&sankey, "path"), count(&sankey, "rect")), (3, 4));
    let bars = "xychart\n  bar [1, 2, 3]\n  line [3, 2, 1]\n";
    let xychart = draw("xychart-marks", "mermaid", bars);
    assert_eq!((count(&xychart, "rect"), count(&xychart, "circle")), (3, 3));
    let points = "quadrantChart\n  A: [0.1, 0.9]\n  B: [0.5, 0.5]\n";
    let quadrant = draw("quadrant-marks", "mermaid", points);
    assert_eq!(count(&quadrant, "ellipse"), 2);
    let commits = "gitGraph\n  commit\n  branch b\n  commit\n  commit\n";
    let git = draw("git-marks", "mermaid", commits);
    assert_eq!((count(&git, "ellipse"), count(&git, "path")), (3, 2));
}

#[test]
fn diagrams_mermaid_and_layout_git_lanes_have_the_order_of_the_source() {
    let source =
        "gitGraph\n  commit\n  branch late order: 2\n  branch early order: 1\n  branch plain\n";
    let lanes = |source: &str| {
        let svg = draw("git-lanes", "mermaid", source);
        let mut names: Vec<_> = checks::texts(&svg)
            .into_iter()
            .filter(|text| ["main", "late", "early", "plain"].contains(&text.content.as_str()))
            .collect();
        names.sort_by(|a, b| a.top.total_cmp(&b.top));
        names
            .into_iter()
            .map(|text| text.content)
            .collect::<Vec<_>>()
    };
    assert_eq!(lanes(source), ["main", "plain", "early", "late"]);
    let config = "---\nconfig:\n  gitGraph:\n    mainBranchOrder: 3\n---\n";
    let moved = lanes(&format!("{config}{source}"));
    assert_eq!(moved, ["plain", "early", "late", "main"]);
}

#[test]
fn diagrams_mermaid_and_layout_a_cherry_pick_line_leaves_the_source_lane() {
    let source = "gitGraph\n  commit\n  branch release\n  commit\n  checkout main\n  commit id: \"fix\"\n  commit\n  commit\n  checkout release\n  cherry-pick id: \"fix\"\n";
    let svg = draw("git-cherry-pick", "mermaid", source);
    let line = svg
        .lines()
        .find(|line| line.starts_with("<path") && line.contains("stroke-dasharray"))
        .expect("the line of the cherry-pick");
    let numbers: Vec<f64> = checks::attribute(line, "d")
        .expect("the path data")
        .split(|c: char| c == ' ' || c.is_ascii_alphabetic())
        .filter_map(|part| part.parse().ok())
        .collect();
    let in_source_lane = numbers
        .as_chunks::<2>()
        .0
        .iter()
        .filter(|at| at[1] == numbers[1]);
    assert_eq!(in_source_lane.count(), 1, "{line}");
}

#[test]
fn diagrams_mermaid_and_layout_bars_have_the_height_of_their_values() {
    let svg = draw("xychart-height", "mermaid", "xychart\n  bar [10, 20, 40]\n");
    let heights: Vec<f64> = svg
        .split("<rect")
        .skip(1)
        .filter_map(|tag| checks::number(tag, "height"))
        .collect();
    assert!((heights[1] / heights[0] - 2.0).abs() < 0.02, "{heights:?}");
    assert!((heights[2] / heights[0] - 4.0).abs() < 0.02, "{heights:?}");
}

/// Draws a chart in both directions, checks its labels, and returns one
/// number of each `element` along the value axis.
fn along_the_values(
    source: &str,
    labels: &[&str],
    element: &str,
    [upright, level]: [&str; 2],
) -> [Vec<f64>; 2] {
    [("xychart", upright), ("xychart horizontal", level)].map(|(head, name)| {
        let source = format!("{head}\n  {source}\n");
        let svg = draw(&source, "mermaid", &source);
        assert_has_texts(&source, &svg, labels);
        svg.split(element)
            .skip(1)
            .filter_map(|tag| checks::number(tag, name))
            .collect()
    })
}

#[test]
fn diagrams_mermaid_and_layout_small_values_have_a_full_axis() {
    let cases: [(&str, &[&str]); 7] = [
        ("line [1e-14, 2e-14]", &["1e-14", "1.2e-14", "2e-14"]),
        ("line [-2e-14, 2e-14]", &["-2e-14", "0", "2e-14"]),
        ("line [1e-300, 4e-300]", &["1e-300", "4e-300"]),
        ("line [0.00001, 0.00002]", &["1e-5", "1.2e-5", "2e-5"]),
        ("line [1, 1.000000001]", &["1", "1.0000000005"]),
        ("y-axis 0 --> 1e-14\n  line [0, 1e-14]", &["2e-15", "1e-14"]),
        ("x-axis 1e-9 --> 2e-9\n  line [1, 2]", &["1e-9", "1.2e-9"]),
    ];
    for (source, labels) in cases {
        for points in along_the_values(source, labels, "<circle", ["cy", "cx"]) {
            let far = (points[1] - points[0]).abs();
            assert!(far >= 200.0, "{source}: {points:?}");
        }
    }
    let labels = &["2e-15", "1e-14"];
    for lengths in along_the_values("bar [1e-14]", labels, "<rect", ["height", "width"]) {
        assert_eq!(lengths, [300.0]);
    }
}

#[test]
fn diagrams_mermaid_and_layout_the_labels_of_a_small_range_are_beside_the_plot() {
    let cases: [(&str, &str, &[&str]); 4] = [
        (
            "x-axis 1e-314 --> 1.1e-314",
            "x-axis 1 --> 1.1",
            &["1e-314", "1.1e-314"],
        ),
        (
            "x-axis 1.1e-314 --> 1e-314",
            "x-axis 1.1 --> 1",
            &["1e-314", "1.1e-314"],
        ),
        (
            "y-axis 1e-314 --> 1.1e-314",
            "y-axis 1 --> 1.1",
            &["1e-314", "1.1e-314"],
        ),
        (
            "x-axis 1e-310 --> 3e-310",
            "x-axis 1 --> 3",
            &["1e-310", "3e-310"],
        ),
    ];
    let places = |source: &str, labels: &[&str]| {
        ["xychart", "xychart horizontal"].map(|head| {
            let source = format!("{head}\n  {source}\n  line [1, 2]\n");
            let svg = draw(&source, "mermaid", &source);
            assert_has_texts(&source, &svg, labels);
            let places: Vec<_> = svg
                .split("<text ")
                .skip(1)
                .map(|tag| (checks::number(tag, "x"), checks::number(tag, "y")))
                .collect();
            places
        })
    };
    for (small, ordinary, labels) in cases {
        assert_eq!(places(small, labels), places(ordinary, &[]), "{small}");
    }
    for head in ["xychart", "xychart horizontal"] {
        let source = format!("{head}\n  x-axis 1e-314 --> 1.000001e-314\n  line [1, 2]\n");
        assert!(!draw(&source, "mermaid", &source).contains(">0</text>"));
    }
}

#[test]
fn diagrams_mermaid_and_layout_a_rounded_label_stays_at_the_end_of_its_axis() {
    let place = |head: &str, axis: &str| {
        let source = format!("{head}\n  {axis}\n  line [1, 2]\n");
        let svg = draw(&source, "mermaid", &source);
        let (before, _) = svg.split_once(">7.5</text>").expect(&source);
        let tag = before.rsplit('<').next().unwrap_or_default();
        (checks::number(tag, "x"), checks::number(tag, "y"))
    };
    for head in ["xychart", "xychart horizontal"] {
        assert_eq!(
            place(head, "x-axis 7.5 --> 7.500000000000001"),
            place(head, "x-axis 7.5 --> 8"),
        );
    }
}

#[test]
fn diagrams_mermaid_and_layout_values_nearer_than_an_axis_step_have_one_place() {
    for source in ["line [0, 5e-324]", "line [1, 1.0000000000000002]"] {
        for points in along_the_values(source, &[], "<circle", ["cy", "cx"]) {
            assert_eq!(points[0], points[1], "{source}");
        }
    }
}

#[test]
fn diagrams_mermaid_and_layout_a_wrong_chart_gives_a_message_with_its_line() {
    let cases = [
        ("pie\n  \"a\" : x", "line 2: the value of a pie slice"),
        ("pie\n  \"a\" : 0", "no slice with a value"),
        (
            "mindmap\n  a\n  b",
            "line 3: the mindmap has more than one root",
        ),
        ("mindmap", "no topic"),
        ("gitGraph\n  checkout x", "line 2: there is no branch 'x'"),
        ("gitGraph\n  commit\n  merge main", "cannot be merged"),
        (
            "gitGraph\n  cherry-pick id: \"q\"",
            "there is no commit 'q'",
        ),
        ("timeline\n  : event", "line 2: an event has no time period"),
        ("quadrantChart\n  A: [2, 0.5]", "two numbers from 0 to 1"),
        (
            "xychart\n  bar [1, b]",
            "a value of a series is not a number",
        ),
        ("xychart\n  x-axis [a]", "no 'bar' and no 'line'"),
        ("sankey\nA,B,1\nB,A,1", "go in a circle"),
        ("sankey\nA,B", "a source, a target and a value"),
        ("C4Context\n  Rel(a, b, \"x\")", "there is no element 'a'"),
        (
            "C4Context\n  Person(a, \"A\")\n  Boundary(b, \"B\") {",
            "no closing '}'",
        ),
        ("C4Context\n  Rocket(a, \"A\")", "'Rocket' is not supported"),
    ];
    for (source, message) in cases {
        let error = render_diagram_svg("mermaid", source, &DiagramOptions::default())
            .expect_err("the source is wrong");
        assert!(error.contains(message), "{source:?}: {error}");
    }
}

#[test]
fn diagrams_mermaid_and_layout_stops_at_the_size_limits() {
    let options = DiagramOptions {
        max_nodes: 8,
        max_edges: 8,
        ..DiagramOptions::default()
    };
    let lines = |head: &str, line: &dyn Fn(usize) -> String| {
        let body: Vec<String> = (0..9).map(line).collect();
        format!("{head}\n{}", body.join("\n"))
    };
    let sources = [
        lines("pie", &|i| format!("\"{i}\" : 1")),
        lines("mindmap\n r", &|i| format!("  t{i}")),
        lines("gitGraph", &|_| "commit".to_owned()),
        lines("timeline", &|i| format!("{i} : e")),
        lines("quadrantChart", &|i| format!("p{i}: [0.5, 0.5]")),
        lines("xychart", &|_| "bar [1]".to_owned()),
        lines("sankey", &|i| format!("a{i},b,1")),
        lines("C4Context", &|i| format!("Person(p{i}, \"P\")")),
    ];
    for source in &sources {
        let error = render_diagram_svg("mermaid", source, &options).expect_err("over the limit");
        assert!(error.contains("limit"), "{source}: {error}");
        assert!(render_diagram_svg("mermaid", source, &DiagramOptions::default()).is_ok());
    }
}

/// Words and signs that reach different parts of the parsers.
const TOKENS: &[&str] = &[
    "\n",
    " ",
    ":",
    ",",
    "\"",
    "[",
    "]",
    "(",
    ")",
    "{",
    "}",
    "-->",
    "->",
    "title ",
    "section ",
    "commit",
    "branch ",
    "merge ",
    "checkout ",
    "x-axis ",
    "line ",
    "bar ",
    "0",
    "-1",
    "1e9",
    "1e-9",
    "0.0001",
    "99999999",
    "Rel(",
    "Boundary(",
    ":::",
    "%%",
    "<br>",
    "subgraph ",
    "end",
    "rank=same",
    "a",
    "main",
];

#[test]
fn diagrams_mermaid_and_layout_changed_sources_give_a_drawing_or_a_message() {
    let sources: Vec<(&str, &str)> = CHARTS
        .iter()
        .map(|chart| ("mermaid", chart.source))
        .chain(CASES.iter().map(|case| (case.kind, case.source)))
        .collect();
    fuzz(&sources, TOKENS, 6000);
}

#[test]
fn diagrams_mermaid_and_layout_random_graphs_have_no_covered_node() {
    let mut rng = Rng(11);
    for round in 0..150 {
        let nodes = 2 + rng.below(24);
        let mut source = String::from("digraph {\n");
        if round % 2 == 1 {
            source.push_str("rankdir=LR;\n");
        }
        if round % 3 == 0 {
            for group in 0..3 {
                let members = (0..nodes).filter(|node| node % 4 == group);
                let list: Vec<String> = members.map(|node| format!("n{node};")).collect();
                let list = list.join(" ");
                source.push_str(&format!(
                    "subgraph cluster_{group} {{ label=g{group}; {list} }}\n"
                ));
            }
        }
        for _ in 0..nodes + rng.below(nodes * 2) {
            let (from, to) = (rng.below(nodes), rng.below(nodes));
            source.push_str(&format!("n{from} -> n{to};\n"));
        }
        source.push('}');
        let svg = render_diagram_svg("dot", &source, &DiagramOptions::default())
            .unwrap_or_else(|error| panic!("{source}: {error}"));
        checks::check_svg("random graph", &svg);
        assert_eq!(metrics::of(&svg).box_overlaps, 0, "{source}");
    }
}

fn grouped_graph(groups: usize, edges: usize) -> String {
    let nodes = groups * 4;
    let mut source = String::from("digraph G {\n");
    for group in 0..groups {
        source.push_str(&format!(
            "subgraph cluster_{group} {{\n  label=\"G{group}\";\n"
        ));
        for node in group * 4..group * 4 + 4 {
            source.push_str(&format!("  n{node};\n"));
        }
        source.push_str("}\n");
    }
    for edge in 0..edges {
        let (from, to) = ((edge * 7) % nodes, (edge * 13 + 5) % nodes);
        source.push_str(&format!("n{from} -> n{to};\n"));
    }
    source.push_str("}\n");
    source
}

#[test]
fn diagrams_mermaid_and_layout_the_most_groups_are_drawn_before_a_deadline() {
    let mut doc = document("dot", &grouped_graph(64, 1024));
    let mut context = Context::pure();
    context.set_deadline(Some(Instant::now() + Duration::from_secs(20)));
    let stats = expand_diagrams(&mut doc, &DiagramOptions::default(), &mut context);
    assert_eq!(stats.map(|stats| stats.rendered), Ok(1));
}
