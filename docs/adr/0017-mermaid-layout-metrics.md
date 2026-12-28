# 0017. Measured layout metrics and edge routing of Mermaid diagrams

Status. Accepted. Recorded and accepted on 2026-12-23.

## Context

The Mermaid 12.4.1 reference SVGs show wider nodes and smaller gaps between ranks than Weavon used. The reference routes long edges around nodes and draws a small bridge where two lines cross. Opposite edges have separate lines, arrowheads and labels.

## Decision

1. [Metrics](../../crates/weavon/src/diagrams/metrics.rs) holds the measurements for each layout. Flowcharts, ER, class and state diagrams use Mermaid spacing. DOT, D2 and C4 keep their existing layout and rounded bends.
2. A plain Mermaid flowchart node has a minimum label width of 120 pixels, 16 pixels of horizontal padding and 12 pixels of vertical padding. One line is 21 pixels high. That gives a minimum box of 152 by 45 pixels. Nodes and ranks have a 40 pixel gap. The canvas includes an 8 pixel margin.
3. Each node side orders its ports by the position of the opposite end. A group with one port shifts it by half the port spacing. The other end uses that position to order its own ports.
4. An edge turns in the channels between ranks. A long edge keeps one straight lane past intermediate nodes. The router tries the nearer side first. Disjoint runs can share a channel lane. When two runs exchange ports, one changes lanes midway so their stems stay apart.
5. A channel widens to fit its lanes, labels and group borders. Bends have a radius of up to 7 pixels. A horizontal flowchart edge can bridge a vertical edge with a 6 pixel arc.
6. A virtual point starts beside its target in the rank order. For ungrouped layouts, straight chains align in one column. On small top-down graphs the layout tries other positions within the current width for ranks with one node. It scores the routed lines by crossings and overlaps, then by bends and total length.
7. Edge labels try small offsets across the line before moving a full label width. This keeps the labels of opposite edges beside their own lines.
8. A named group forms a single block as in [ADR 0016](0016-group-endpoints.md) unless an edge links a member to an outside node. In that case the layout places the members with the outside nodes so it can route the edge around them.
9. The renderer version changes to invalidate cached drawings.

## Reasons

- The measurements come from reference SVGs, like the theme colors in [ADR 0015](0015-theme-model.md).
- One struct keeps the spacing of the shared layered layout in one place and leaves the DOT and D2 output unchanged.
- Orthogonal edges with rounded corners follow the reference drawing and remove the long diagonals of crossing edges.
- Separate ports keep opposite arrows and their labels apart.
- One straight lane for a long edge removes the tight bends around every intermediate rank and follows the outer path of the reference.
- Keeping a group with an outside member edge in the shared layout routes that edge around the sibling nodes instead of through them.
- A bridge arc over a crossing, lane order that minimizes crossings and a small search over node columns keep the few crossings of the reference readable.
- One column for a straight chain removes the bends between its ranks and keeps the fan-out of the reference.
- The SVG builder passes the margin to the shared canvas size check.

## Rejected options

- **Change the shared constants for every language.** DOT and D2 would change without a reference of their own.
- **Read the layout constants of Mermaid source.** The values come from the oracle output, as ADR 0015 requires for themes.
- **Round every polyline in `Svg`.** Lifelines, dividers and member rules are not routed edges and keep their sharp corners.
- **Draw opposite edges as one double-headed line.** The two labels then compete for one place and the direction of each edge is lost.
- **Give all edges on one node side the same boundary point.** Their first segments merge and the arrows stack on one line.
- **Route a long edge through the virtual point of every intermediate rank.** It bends around each rank and shares lines with other edges.
- **Collapse a group that has an edge from a member to the outside.** The edge leaves the member node and runs through the other nodes of the box.
