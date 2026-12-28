//! Layout metrics of the Mermaid corpus.
//!
//! The metrics read the SVG that the renderers write, so they work for every
//! diagram type and need no access to the layout internals. Run the corpus
//! test with `--nocapture` to see one line per diagram.

mod support;

use support::corpus::{self, Expect};
use support::metrics;
use weavon::diagrams::{DiagramOptions, render_diagram_svg};

#[test]
fn counts_crossings_bends_and_overlaps() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100" width="100" height="100" font-size="14">
<defs>
<marker id="rd-00000000-arrow" viewBox="0 0 10 10"><path d="M0 0 L10 5 L0 10 z" fill="#333333"/></marker>
</defs>
<rect x="0" y="0" width="10" height="10" fill="#eef2ff"/>
<rect x="5" y="5" width="10" height="10" fill="#eef2ff"/>
<rect x="50" y="50" width="10" height="10" fill="#f8f8f8"/>
<path d="M0 0 L10 10" fill="none" stroke="#333333" stroke-width="1.5"/>
<path d="M0 10 L10 0" fill="none" stroke="#333333" stroke-width="1.5"/>
<path d="M20 0 L20 10 L30 10" fill="none" stroke="#333333" stroke-width="1.5"/>
</svg>"##;
    let measured = metrics::of(svg);
    assert_eq!(measured.boxes, 2, "the group box is not a node");
    assert_eq!(measured.box_overlaps, 1);
    assert_eq!(measured.edges, 3, "the marker path is not an edge");
    assert_eq!(measured.crossings, 1);
    assert_eq!(measured.bends, 1);
    let expected = 2.0 * 200f64.sqrt() + 20.0;
    assert!(
        (measured.edge_length - expected).abs() < 0.01,
        "edge length {} is not {expected}",
        measured.edge_length
    );
    assert_eq!((measured.width, measured.height), (100.0, 100.0));
}

#[test]
fn reports_the_metrics_of_the_corpus() {
    let options = DiagramOptions::default();
    for entry in corpus::entries()
        .into_iter()
        .filter(|entry| entry.expect == Expect::Ok)
    {
        let source = corpus::source(&entry);
        let svg = render_diagram_svg(&entry.kind, &source, &options)
            .unwrap_or_else(|error| panic!("{}: {error}", entry.file));
        if let Ok(folder) = std::env::var("WEAVON_DIAGRAM_OUT") {
            std::fs::write(format!("{folder}/{}.svg", entry.file), &svg).expect("write the SVG");
        }
        let measured = metrics::of(&svg);
        let bridges = svg.matches(" A6 6 0 0 ").count();
        assert_eq!(measured.box_overlaps, 0, "{}", entry.file);
        match entry.file.as_str() {
            "flowchart-crossing.mmd" => {
                assert!(measured.crossings <= 17, "{} crossings", measured.crossings);
                assert_eq!(bridges, measured.crossings);
            }
            "flowchart-fanout.mmd" => assert_eq!((measured.crossings, bridges), (3, 3)),
            "flowchart-group-endpoint.mmd" => assert_eq!((measured.crossings, bridges), (0, 0)),
            "state-basic.mmd" => {
                let geometry = metrics::geometry(&svg);
                for pair in [1, 5] {
                    let [a, b] = geometry.edges[pair].as_slice() else {
                        panic!("expected a straight transition")
                    };
                    let [c, d] = geometry.edges[pair + 1].as_slice() else {
                        panic!("expected a straight return")
                    };
                    assert_eq!((a.0, c.0, a.1, b.1), (b.0, d.0, d.1, c.1));
                    assert_ne!(a.0, c.0);
                }
                for label in ["start", "stop", "block", "resume"] {
                    assert!(svg.contains(&format!(">{label}</text>")));
                }
            }
            _ => {}
        }
        println!(
            "{:<24} boxes={:<3} edges={:<3} overlaps={} crossings={} bridges={bridges} bends={} length={:.1} size={:.0}x{:.0}",
            entry.file,
            measured.boxes,
            measured.edges,
            measured.box_overlaps,
            measured.crossings,
            measured.bends,
            measured.edge_length,
            measured.width,
            measured.height,
        );
        assert!(measured.boxes > 0, "{}: no boxes", entry.file);
        assert!(
            measured.width > 0.0 && measured.height > 0.0,
            "{}: no canvas",
            entry.file
        );
        assert!(
            measured.edge_length.is_finite(),
            "{}: edge length is not finite",
            entry.file
        );
    }
}
