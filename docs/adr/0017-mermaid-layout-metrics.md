# 0017. Measured layout metrics and edge routing of Mermaid diagrams

Status. Accepted. Recorded and accepted on 2026-12-23.

## Context

The visual oracle showed that Weavon diagrams were narrower and more compact than the Mermaid 12.4.1 reference. Weavon nodes used 14 by 9 pixels of padding, ranks were 60 pixels apart, the canvas kept 16 pixels around the drawing, and an edge was a sharp polyline between its virtual points, so edges between different columns became diagonals. The reference draws a plain one-line node 152 by 45 pixels, keeps 40 pixels between ranks and between nodes of one rank, keeps 8 pixels around the drawing, and routes an edge along the ranks with corners of radius 7 pixels. Two edges in opposite directions between the same two nodes are two parallel lines in the reference, each with its own label, while Weavon drew them on one line. The reference keeps every arrow and line separate, routes a long edge along one straight lane outside the intermediate nodes, keeps the edges of a subgraph clear of its member nodes, and bends a horizontal edge over a vertical edge at a crossing. The reference also puts a straight chain of nodes in one column and orders the ports of a fan-out to keep its crossings few.

## Decision

1. `Metrics` in `crates/weavon/src/diagrams/metrics.rs` holds the measured sizes and spacing of one diagram language. `Metrics::mermaid()` holds the values of the Mermaid 12.4.1 reference and `Metrics::weavon()` holds the earlier values for DOT and D2.
2. The diagram kind selects the metrics, as it selects the theme. Flowchart, ER, class and state layouts receive the Mermaid metrics. DOT and D2 keep the Weavon metrics and the sharp polyline.
3. A plain Mermaid node has a label of at least 120 pixels, 16 pixels of horizontal padding and 12 pixels of vertical padding. The line height of a label is 21 pixels, which is 1.5 times the 14 pixel font.
4. When `Metrics::orthogonal_edges` is true, every edge takes its own port on each node side. A side sorts its incident edges by the lateral position of the other end and gives them evenly spaced offsets based on `port_spacing`, limited to the node width. A single edge to a group endpoint takes half `port_spacing`, so it does not lie on the port of a member node. The renderer starts and ends the path on the node outline at the lateral coordinate of the port, so the first and last segments are straight.
5. An adjacent edge leaves its source port, turns in its own lane inside the channel after the source rank, and enters its target port. A long edge takes one lateral lane through the intermediate ranks, outside the intermediate node boxes, and turns only in the first and last rank boundaries. The horizontal runs at a rank boundary take separate lanes in the free part of the channel outside group boxes, ordered to keep the number of crossings between a lane and the vertical runs at its ends small. A rank boundary whose edge count needs more room widens to fit `lane_spacing`, so the lanes of a fan-out stay apart. The renderer draws the path with a corner radius of `bend_radius` and draws a horizontal segment over a vertical edge of another edge as a bridge arc of `bridge_radius`. A rank boundary between groups adds `group_rank_extra`, which is the group padding and one title line, so stacked group boxes do not overlap.
6. The initial order of a rank follows the node index of a real node and of the target node of a virtual point, so a long edge starts beside the node it leads to. After ordering, a chain of nodes with one neighbor per rank aligns in one column, and a single node between one left and one right neighbor moves to their middle. The renderer version changes, because the drawing of every Mermaid diagram changes and the cache key holds the version.
7. `place_edge_labels` tries small distances across an edge before it moves one label width away, so every label stays beside its own line even when two edges run close together.
8. A targeted group with no edge between a member and an outside node collapses to one layout block. A targeted group with such an edge stays in the shared layout, so its edges route around the member nodes. The virtual point of a long edge that touches one group takes that group, which keeps a collapsed or uncollapsed group compact.
9. `Svg` holds its canvas margin and the renderers of Mermaid diagrams set it from the metrics.

## Reasons

- The values are measured from the reference SVGs like the values of the theme, so the comparison stays a black-box check with a number.
- One struct keeps the spacing of the shared layered layout in one place and leaves the DOT and D2 output unchanged.
- Orthogonal edges with rounded corners follow the reference drawing and remove the long diagonals of crossing edges.
- A port per edge and a lane per horizontal run keep every arrow and line separate, so no two edges merge and no label loses its line.
- One straight lane for a long edge removes the tight bends around every intermediate rank and follows the outer path of the reference.
- Keeping a group with an outside member edge in the shared layout routes that edge around the sibling nodes instead of through them.
- A bridge arc over a crossing and lane order that minimizes crossings keep the few crossings of the reference readable.
- One column for a straight chain removes the bends between its ranks and keeps the fan-out of the reference.
- A margin field on `Svg` keeps one canvas calculation for every renderer.

## Rejected options

- **Change the shared constants for every language.** DOT and D2 would change without a reference of their own.
- **Read the layout constants of Mermaid source.** The values come from the oracle output, as ADR 0015 requires for themes.
- **Round every polyline in `Svg`.** Lifelines, dividers and member rules are not routed edges and keep their sharp corners.
- **Draw opposite edges as one double-headed line.** The two labels then compete for one place and the direction of each edge is lost.
- **Give all edges on one node side the same boundary point.** Their first segments merge and the arrows stack on one line.
- **Route a long edge through the virtual point of every intermediate rank.** It bends around each rank and shares lines with other edges.
- **Collapse a group that has an edge from a member to the outside.** The edge leaves the member node and runs through the other nodes of the box.
