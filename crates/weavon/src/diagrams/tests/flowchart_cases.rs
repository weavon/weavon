use super::*;

#[test]
fn flowchart_top_down_draws_each_shape_and_edge_label() {
    let svg = render(
        "mermaid",
        "flowchart TD\n\
         A[Box] --> B(Rounded)\n\
         B --> C([Stadium])\n\
         C -->|yes| D{Diamond}\n\
         D -- no --> E((Circle))\n\
         E -.-> F[(Database)]\n\
         F ==> G[\"Label with [chars]\"]\n\
         G --- A2\n",
    );
    assert_svg(&svg);
    for label in [
        "Box",
        "Rounded",
        "Stadium",
        "Diamond",
        "Circle",
        "Database",
        "Label with [chars]",
        ">yes<",
        ">no<",
    ] {
        assert!(svg.contains(label), "{label}: {svg}");
    }
    assert!(svg.contains("-arrow\" viewBox="));
    assert!(svg.contains("marker-end=\"url(#rd-"));
    assert!(svg.contains("<polygon"), "diamond");
    assert!(svg.contains("<ellipse"), "circle");
    assert!(svg.contains("stroke-dasharray=\"5 4\""), "dotted edge");
    assert!(svg.contains("stroke-width=\"3\""), "thick edge");
    // `---` has no arrowhead: 7 edges, 6 arrowheads.
    assert_eq!(svg.matches("marker-end=").count(), 6);
}

#[test]
fn flowchart_cross_and_circle_arrowheads_use_their_marker() {
    let svg = render("mermaid", "flowchart LR\n A --x B\n B --o C\n");
    assert_svg(&svg);
    assert!(svg.contains("-cross\""), "{svg}");
    assert!(svg.contains("-circle\""), "{svg}");
    assert!(svg.contains("marker-end=\"url(#rd-"), "{svg}");
}

#[test]
fn flowchart_directions_change_the_axis() {
    let down = render("mermaid", "graph TD\nA --> B");
    let right = render("mermaid", "graph LR\nA --> B");
    let view = |svg: &str| -> (f64, f64) {
        let start = svg.find("viewBox=\"").unwrap() + 9;
        let parts: Vec<f64> = svg[start..]
            .split('"')
            .next()
            .unwrap()
            .split(' ')
            .map(|p| p.parse().unwrap())
            .collect();
        (parts[2], parts[3])
    };
    let (down_a, down_b) = (text_point(&down, "A"), text_point(&down, "B"));
    let (right_a, right_b) = (text_point(&right, "A"), text_point(&right, "B"));
    assert!(down_b.1 > down_a.1 && down_b.0 == down_a.0, "{down}");
    assert!(right_b.0 > right_a.0 && right_b.1 == right_a.1, "{right}");
    assert!(view(&down).1 > 0.0);
    assert!(view(&right).0 > 0.0);
    for direction in ["TB", "BT", "RL"] {
        assert_svg(&render(
            "mermaid",
            &format!("flowchart {direction}\nA --> B --> C"),
        ));
    }
    assert!(
        render_diagram_svg("mermaid", "flowchart XY\nA-->B", &DiagramOptions::default()).is_err()
    );
}

#[test]
fn mermaid_flowchart_uses_wide_nodes_and_canvas_margin() {
    let svg = render("mermaid", "flowchart TD\nA --> B");
    assert!(
        svg.contains("viewBox=\"-84 -8 168 146\""),
        "the canvas keeps 8 pixels around the drawing: {svg}"
    );
    assert!(
        svg.contains("<rect x=\"-76\" y=\"0\" width=\"152\" height=\"45\""),
        "a one-line node is 152 by 45 pixels: {svg}"
    );
}

#[test]
fn mermaid_flowchart_routes_edges_orthogonally_with_rounded_corners() {
    let bent = render("mermaid", "flowchart TD\nA --> B\nB --> C\nA --> C");
    assert!(
        bent.contains(" Q"),
        "a bent edge turns with a rounded corner: {bent}"
    );
    assert!(
        !bent.contains(" L0 45 L0 85"),
        "the straight edge does not turn: {bent}"
    );
    let dot = render("dot", "digraph { a -> b }");
    assert!(
        !dot.contains(" Q"),
        "a DOT edge keeps its sharp polyline: {dot}"
    );
}

#[test]
fn opposite_edges_run_side_by_side_and_keep_their_labels() {
    let svg = render("mermaid", "flowchart TD\nA -->|there| B\nB -->|back| A");
    assert_svg(&svg);
    let edges: Vec<&str> = svg
        .split("<path d=\"")
        .skip(1)
        .filter(|part| part.contains("marker-end="))
        .filter_map(|part| part.split('"').next())
        .collect();
    assert_eq!(edges.len(), 2, "{svg}");
    assert_ne!(
        edges[0], edges[1],
        "the two opposite edges share one path: {svg}"
    );
    let there = text_point(&svg, "there");
    let back = text_point(&svg, "back");
    assert_ne!(there.0, back.0, "the labels overlap: {svg}");
    assert!(
        there.0.abs() < 76.0 && back.0.abs() < 76.0,
        "a label is pushed outside the nodes: {svg}"
    );
}

fn assert_edges_axis_aligned_and_apart(svg: &str) {
    let segments = arrow_segments(svg);
    assert!(!segments.is_empty(), "{svg}");
    for &(a, b) in &segments {
        let straight = (a.0 - b.0).abs() < 0.05 || (a.1 - b.1).abs() < 0.05;
        assert!(straight, "a segment is diagonal: {a:?} to {b:?}\n{svg}");
    }
    for (index, &(a, b)) in segments.iter().enumerate() {
        for &(c, d) in segments.iter().skip(index + 1) {
            let vertical =
                (a.0 - b.0).abs() < 0.05 && (c.0 - d.0).abs() < 0.05 && (a.0 - c.0).abs() < 0.5;
            let horizontal =
                (a.1 - b.1).abs() < 0.05 && (c.1 - d.1).abs() < 0.05 && (a.1 - c.1).abs() < 0.5;
            if vertical {
                let overlap = a.1.max(b.1).min(c.1.max(d.1)) - a.1.min(b.1).max(c.1.min(d.1));
                assert!(
                    overlap <= 0.5,
                    "two edges overlap on x={}: {a:?} {b:?} {c:?} {d:?}\n{svg}",
                    a.0
                );
            }
            if horizontal {
                let overlap = a.0.max(b.0).min(c.0.max(d.0)) - a.0.min(b.0).max(c.0.min(d.0));
                assert!(
                    overlap <= 0.5,
                    "two edges overlap on y={}: {a:?} {b:?} {c:?} {d:?}\n{svg}",
                    a.1
                );
            }
        }
    }
}

#[test]
fn mermaid_edges_take_their_own_ports_and_do_not_overlap() {
    let crossing = "flowchart TB\n\
                    n0 --> n1\n\
                    n1 --> n2\n\
                    n2 --> n3\n\
                    n0 --> n2\n\
                    n1 --> n3\n\
                    n0 --> n3\n";
    let grouped = "flowchart TD\n\
                   hub[Build hub] --> deps\n\
                   hub --> docs\n\
                   subgraph deps [Dependency jobs]\n\
                     fetch[Fetch sources] --> compile[Compile]\n\
                   end\n\
                   subgraph docs [Documentation jobs]\n\
                     write[Write pages]\n\
                   end\n\
                   compile --> hub\n\
                   write --> hub\n";
    let parallel = "flowchart TD\nA --> B\nA --> B\nA --> C\n";
    for (name, source) in [
        ("crossing", crossing),
        ("grouped", grouped),
        ("parallel", parallel),
    ] {
        let svg = render("mermaid", source);
        assert_edges_axis_aligned_and_apart(&svg);
        if name == "grouped" {
            assert_eq!(
                svg.matches(" A6 6 0 0 ").count(),
                0,
                "a group endpoint edge crosses a return edge: {svg}"
            );
        }
    }
}

#[test]
fn mermaid_skip_edges_draw_few_crossings() {
    let mut source = String::from("flowchart TB\n");
    for step in [1usize, 3, 5] {
        for start in 0..(12 - step) {
            source.push_str(&format!("n{start} --> n{}\n", start + step));
        }
    }
    let svg = render("mermaid", &source);
    assert_svg(&svg);
    assert_edges_axis_aligned_and_apart(&svg);
    let bridges = svg.matches(" A6 6 0 0 ").count();
    assert!(
        bridges <= 18,
        "the skip graph draws {bridges} edge crossings: {svg}"
    );
}

#[test]
fn a_long_mermaid_edge_keeps_one_straight_lane() {
    let svg = render("mermaid", "flowchart TB\nA --> B --> C --> D\nA --> D\n");
    assert_edges_axis_aligned_and_apart(&svg);
    let path = svg
        .split("<path d=\"")
        .skip(1)
        .filter(|part| part.contains("marker-end="))
        .filter_map(|part| part.split('"').next())
        .last()
        .unwrap_or_else(|| panic!("no edge path\n{svg}"));
    let segments = arrow_segments(&format!("</defs><path d=\"{path}\"/></svg>"));
    let longest = segments
        .iter()
        .map(|&(a, b)| (a.1 - b.1).abs())
        .fold(0.0, f64::max);
    assert!(
        longest > 100.0,
        "the long edge has no straight lane longer than 100 pixels: {longest}\n{svg}"
    );
}

#[test]
fn mermaid_fanout_aligns_the_chain_and_bridges_each_crossing() {
    let svg = render(
        "mermaid",
        "flowchart TB\n\
         start[Start] --> hub[Hub]\n\
         start --> b1[B1]\n\
         hub --> a1[A1]\n\
         hub --> a2[A2]\n\
         hub --> a3[A3]\n\
         b1 --> b2[B2]\n\
         b2 --> b3[B3]\n\
         b3 --> b4[B4]\n\
         b4 --> a1\n\
         b4 --> a2\n\
         b4 --> a3\n",
    );
    assert_svg(&svg);
    assert_edges_axis_aligned_and_apart(&svg);
    let b1 = text_point(&svg, "B1");
    for label in ["B2", "B3", "B4"] {
        let point = text_point(&svg, label);
        assert!(
            (point.0 - b1.0).abs() < 0.5,
            "{label} is not aligned with B1: {point:?} against {b1:?}\n{svg}"
        );
    }
    let hub = text_point(&svg, "Hub");
    let b4 = text_point(&svg, "B4");
    assert!(
        hub.0 < b4.0,
        "the Hub branch stays left of the B chain: {hub:?} against {b4:?}\n{svg}"
    );
    assert_eq!(
        svg.matches(" A6 6 0 0 ").count(),
        3,
        "each of the three crossings has a bridge: {svg}"
    );
}

#[test]
fn mermaid_tighten_gives_arrows_a_stem_and_separates_swapped_edges() {
    let svg = render(
        "mermaid",
        "flowchart TB\n\
         p[Start] --> v[Fan]\n\
         p --> m1[Step 1]\n\
         m1 --> m2[Step 2]\n\
         m2 --> m3[Step 3]\n\
         m3 --> m4[Step 4]\n\
         m4 --> s1[End A]\n\
         m4 --> s2[End B]\n\
         v --> s1\n\
         v --> s2\n",
    );
    assert_svg(&svg);
    assert_edges_axis_aligned_and_apart(&svg);
    let paths: Vec<&str> = svg
        .split("<path d=\"")
        .skip(1)
        .filter(|part| part.contains("marker-end="))
        .filter_map(|part| part.split('"').next())
        .collect();
    assert_eq!(paths.len(), 9, "{svg}");
    for path in paths {
        let segments = arrow_segments(&format!("</defs><path d=\"{path}\"/></svg>"));
        let &(a, b) = segments.last().expect("an arrow has a final segment");
        assert!(
            (a.0 - b.0).abs() < 0.05 && (b.1 - a.1).abs() >= 10.0,
            "the arrow has no straight stem: {path}\n{svg}"
        );
    }
    assert!(
        svg.contains(" A6 6 0 0 "),
        "the swapped horizontal lane bridges the vertical run: {svg}"
    );
}

#[test]
fn flowchart_chains_lists_and_subgraphs() {
    let svg = render(
        "mermaid",
        "flowchart LR\n\
         %% a comment\n\
         subgraph one [First group]\n\
           a1 --> a2\n\
         end\n\
         subgraph two\n\
           b1 & b2 --> b3\n\
         end\n\
         a2 --> b1 --> c; c --> d\n\
         classDef warm fill:#f96\n\
         class a1 warm\n",
    );
    assert_svg(&svg);
    assert!(svg.contains("First group"));
    assert!(svg.contains(">two<"));
    // Two group boxes with dashed borders.
    assert_eq!(svg.matches("stroke-dasharray=\"4 3\"").count(), 2);
    // a1→a2, b1→b3, b2→b3, a2→b1, b1→c, c→d.
    assert_eq!(svg.matches("marker-end=").count(), 6);
    let error = render_diagram_svg(
        "mermaid",
        "flowchart TD\nsubgraph x\nA-->B",
        &DiagramOptions::default(),
    )
    .unwrap_err();
    assert!(error.contains("no 'end'"), "{error}");
}

fn segment_enters_rect(a: (f64, f64), b: (f64, f64), rect: Rect) -> bool {
    let (mut low, mut high) = (0.0_f64, 1.0_f64);
    for (from, to, min, max) in [(a.0, b.0, rect.0, rect.2), (a.1, b.1, rect.1, rect.3)] {
        let delta = to - from;
        if delta.abs() < 1e-9 {
            if from <= min || from >= max {
                return false;
            }
            continue;
        }
        let (enter, leave) = ((min - from) / delta, (max - from) / delta);
        low = low.max(enter.min(leave));
        high = high.min(enter.max(leave));
    }
    low < high
}

#[test]
fn worktree_groups_keep_labels_off_other_edges_and_titles_clear() {
    let svg = render(
        "mermaid",
        "flowchart TD\n    \
         Remote[远程仓库<br>Remote Repository] <-->|git push / fetch| Local(.git 本地仓库核心<br>Local Repository<br>Shared Object Database)\n    \
         subgraph MainWT [主工作树 Main Worktree - 文件夹 A]\n        \
           A_Work[工作区<br>Working Directory] -->|git add| A_Stage(暂存区<br>Staging Area/Index)\n    \
         end\n    \
         subgraph LinkedWT1 [链接工作树 Linked Worktree - 文件夹 B]\n        \
           B_Work[工作区<br>Working Directory] -->|git add| B_Stage(暂存区<br>Staging Area/Index)\n    \
         end\n    \
         subgraph LinkedWT2 [链接工作树 Linked Worktree - 文件夹 C]\n        \
           C_Work[工作区<br>Working Directory] -->|git add| C_Stage(暂存区<br>Staging Area/Index)\n    \
         end\n    \
         Local ===|git worktree add| MainWT\n    \
         Local ===|git worktree add| LinkedWT1\n    \
         Local ===|git worktree add| LinkedWT2\n    \
         A_Stage -->|git commit| Local\n    \
         B_Stage -->|git commit| Local\n    \
         C_Stage -->|git commit| Local\n",
    );
    assert_svg(&svg);
    assert_edges_axis_aligned_and_apart(&svg);
    for part in svg.split("<rect").skip(1) {
        let Some(end) = part.find("/>") else {
            continue;
        };
        let tag = &part[..end];
        assert!(
            !tag.contains("stroke=\"none\"") || tag.contains("rx="),
            "a return edge crosses a group title: {tag}\n{svg}"
        );
    }
    let labels = filled_boxes(&svg, "#cccccc", Some(true));
    assert!(labels.len() >= 8, "too few edge labels: {svg}");
    let paths = arrow_paths(&svg);
    for (first, a) in paths.iter().enumerate() {
        for (second, b) in paths.iter().enumerate().skip(first + 1) {
            for &segment in a {
                for &other in b {
                    assert!(
                        !crosses(segment, other),
                        "edges {first} and {second} cross: {segment:?} {other:?}\n{svg}"
                    );
                }
            }
        }
    }
    for (index, &label) in labels.iter().enumerate() {
        let touching: Vec<usize> = paths
            .iter()
            .enumerate()
            .filter(|(_, path)| path.iter().any(|&(a, b)| segment_enters_rect(a, b, label)))
            .map(|(path, _)| path)
            .collect();
        assert!(
            touching.len() <= 1,
            "label {index} at {label:?} covers edges {touching:?}\n{svg}"
        );
        assert!(
            !touching.is_empty(),
            "label {index} at {label:?} touches no edge\n{svg}"
        );
    }
    assert!(
        svg.contains("fill=\"#cccccc\" stroke=\"none\" opacity=\"0.5\""),
        "edge labels use the light translucent background without a border: {svg}"
    );
    let masks = filled_boxes(&svg, "#ffffff", Some(true));
    for label in &labels {
        assert!(
            masks.contains(label),
            "own route must be masked under label {label:?}"
        );
    }
    let mut rows: Vec<(f64, usize)> = Vec::new();
    for label in &labels {
        let middle = (label.1 + label.3) / 2.0;
        if let Some(row) = rows.iter_mut().find(|row| (row.0 - middle).abs() < 0.1) {
            row.1 += 1;
        } else {
            rows.push((middle, 1));
        }
    }
    assert!(
        rows.iter().all(|row| row.1 <= 3),
        "labels of different roles do not share a row: {rows:?}\n{svg}"
    );
    assert!(
        rows.iter().filter(|row| row.1 == 3).count() >= 3,
        "each role has its own aligned row: {rows:?}\n{svg}"
    );
    let (groups, _) = rects(&svg);
    assert_eq!(groups.len(), 3, "expected three groups: {svg}");
    let inside = labels
        .iter()
        .filter(|label| {
            groups.iter().any(|group| {
                group.0 <= label.0 && label.2 <= group.2 && group.1 <= label.1 && label.3 <= group.3
            })
        })
        .count();
    assert!(
        inside >= 6,
        "git add and git commit labels stay inside their groups: {inside}\n{svg}"
    );
    let group_top = groups
        .iter()
        .map(|group| group.1)
        .fold(f64::INFINITY, f64::min);
    let above: Vec<Rect> = labels
        .iter()
        .copied()
        .filter(|label| label.3 <= group_top && label.3 > group_top - 64.0)
        .collect();
    assert_eq!(
        above.len(),
        3,
        "three worktree labels sit above the groups: {svg}"
    );
    for label in above {
        assert!(
            group_top - label.3 >= 12.0,
            "labels above a group keep clear of its border: {label:?} top {group_top}\n{svg}"
        );
    }
}

#[test]
fn left_to_right_flow_labels_share_a_column() {
    let svg = render(
        "mermaid",
        "flowchart LR\n    A{Ready?} -->|yes| B[Process items]\n    A -->|no| C[Queue]\n",
    );
    assert_svg(&svg);
    let labels = filled_boxes(&svg, "#cccccc", Some(true));
    assert_eq!(labels.len(), 2, "{svg}");
    let columns: Vec<f64> = labels
        .iter()
        .map(|label| (label.0 + label.2) / 2.0)
        .collect();
    assert!(
        (columns[0] - columns[1]).abs() < 0.1,
        "LR labels align in a column: {columns:?}\n{svg}"
    );
}

#[test]
fn long_edge_label_wraps_instead_of_widening_the_drawing() {
    let svg = render(
        "mermaid",
        "flowchart TD\n    A[Start] -->|a deliberately long edge label that would stretch the drawing sideways| B[End]\n",
    );
    assert_svg(&svg);
    let width: f64 = svg
        .split("viewBox=\"")
        .nth(1)
        .and_then(|text| text.split('"').next())
        .and_then(|view| view.split_whitespace().nth(2))
        .and_then(|width| width.parse().ok())
        .unwrap_or(f64::INFINITY);
    assert!(
        width < 260.0,
        "a long label wraps instead of widening the drawing: width {width}\n{svg}"
    );
    assert!(
        svg.matches("<tspan").count() >= 2,
        "the long label has several wrapped lines: {svg}"
    );
}

#[test]
fn dark_labels_mask_their_edges_without_a_light_tint() {
    let svg = render(
        "mermaid",
        "%%{init: {\"theme\": \"dark\"}}%%\nflowchart LR\nA -->|read me| B\n",
    );
    assert_eq!(filled_boxes(&svg, "#1f2020", Some(true)).len(), 1);
    assert!(filled_boxes(&svg, "#cccccc", Some(true)).is_empty());
}

#[test]
fn grouped_horizontal_labels_leave_both_arrowheads_visible() {
    for direction in ["LR", "RL"] {
        let svg = render(
            "mermaid",
            &format!(
                "flowchart {direction}\nsubgraph Phase\nA[Start] -->|collect| B[Finish]\nend\nB -->|repeat| A\nB -->|record| C[Log]\n"
            ),
        );
        let labels = filled_boxes(&svg, "#cccccc", Some(true));
        assert_eq!(labels.len(), 3);
        let mut checked = 0;
        for (a, b) in arrow_segments(&svg) {
            for &rect in &labels {
                if segment_enters_rect(a, b, rect) {
                    assert!(b.0 <= rect.0 - 12.0 || b.0 >= rect.2 + 12.0, "{svg}");
                    checked += 1;
                }
            }
        }
        assert_eq!(checked, 3, "{svg}");
    }
}
