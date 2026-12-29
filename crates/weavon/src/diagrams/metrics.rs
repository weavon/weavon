//! The measured sizes and spacing of the diagram layouts.
//!
//! A Mermaid theme is a fact about one version of the oracle, read from the
//! reference SVGs of the visual oracle. The values here follow the same rule.
//! Mermaid 12.4.1 draws a plain one-line node 152 by 45 pixels: a label of
//! 120 by 21 pixels with 16 and 12 pixels of padding. The ranks are 40 pixels
//! apart, the canvas keeps 8 pixels around the drawing and an edge turns
//! with a radius of 7 pixels. Each edge takes its own port on a node side,
//! a long edge keeps one straight lane through the intermediate ranks, and an
//! edge bridges over another edge with a radius of 6 pixels at a crossing.

/// The sizes and spacing of one diagram language.
#[derive(Debug, Clone, Copy)]
pub(crate) struct DrawingMetrics {
    /// The space between the drawing and the edge of the canvas.
    pub(crate) canvas_margin: f64,
    pub(crate) line_height: f64,
    pub(crate) bend_radius: f64,
    pub(crate) bridge_radius: f64,
    pub(crate) orthogonal_edges: bool,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Metrics {
    pub(crate) drawing: &'static DrawingMetrics,
    /// The space between two ranks.
    pub(crate) rank_gap: f64,
    /// The space between two nodes of one rank.
    pub(crate) node_gap: f64,
    /// The space between a group border and its members.
    pub(crate) group_pad: f64,
    /// The space between two sibling group borders.
    pub(crate) group_gap: f64,
    /// The extra rank gap where a group border has a title line, with
    /// room for edge labels and lanes above the title.
    pub(crate) group_rank_extra: f64,
    /// The horizontal padding of a node label.
    pub(crate) node_pad_x: f64,
    /// The vertical padding of a node label.
    pub(crate) node_pad_y: f64,
    /// The narrowest label of a plain box node.
    pub(crate) node_min_width: f64,
    /// The base spacing between the ports of edges on one node side.
    pub(crate) port_spacing: f64,
    /// The smallest distance between the lanes of one channel when many
    /// edges cross the same rank boundary.
    pub(crate) lane_spacing: f64,
}

pub(crate) const MERMAID_LINE_HEIGHT: f64 = 21.0;

impl Metrics {
    pub(crate) const MERMAID: Self = Self::mermaid();
    pub(crate) const WEAVON: Self = Self::weavon();

    pub(crate) fn label_size(&self, lines: &[String]) -> (f64, f64) {
        self.drawing.label_size(lines)
    }

    /// The values of the default Mermaid 12.4.1 look.
    pub(crate) const fn mermaid() -> Metrics {
        Metrics {
            drawing: &DrawingMetrics {
                canvas_margin: 8.0,
                line_height: MERMAID_LINE_HEIGHT,
                bend_radius: 7.0,
                bridge_radius: 6.0,
                orthogonal_edges: true,
            },
            rank_gap: 40.0,
            node_gap: 40.0,
            group_pad: 24.0,
            group_gap: 24.0,
            group_rank_extra: 133.0,
            node_pad_x: 16.0,
            node_pad_y: 12.0,
            node_min_width: 120.0,
            port_spacing: 22.0,
            lane_spacing: 16.0,
        }
    }

    /// The values that DOT and D2 used before the Mermaid alignment.
    pub(crate) const fn weavon() -> Metrics {
        Metrics {
            drawing: &DrawingMetrics {
                canvas_margin: 16.0,
                line_height: super::svg::LINE_HEIGHT,
                bend_radius: 10.0,
                bridge_radius: 0.0,
                orthogonal_edges: false,
            },
            rank_gap: 60.0,
            node_gap: 36.0,
            group_pad: 14.0,
            group_gap: 12.0,
            group_rank_extra: 0.0,
            node_pad_x: 14.0,
            node_pad_y: 9.0,
            node_min_width: 24.0,
            port_spacing: 0.0,
            lane_spacing: 0.0,
        }
    }
}

impl DrawingMetrics {
    pub(crate) fn label_size(&self, lines: &[String]) -> (f64, f64) {
        (
            super::svg::label_size(lines).0,
            lines.len().max(1) as f64 * self.line_height,
        )
    }
}
