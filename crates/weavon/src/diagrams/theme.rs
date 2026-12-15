//! The colors of the built-in diagram themes.
//!
//! A theme is a versioned fact, not a permanent constant. The default
//! values come from the default theme of the oracle, Mermaid 12.4.1, read
//! from the reference SVGs of the visual oracle. A new oracle version can
//! change them, so a change of a value is a deliberate update with a new
//! renderer version.

/// A named set of colors for drawing one diagram.
///
/// The fields name a purpose, not a Mermaid variable. Only the purposes
/// that Weavon draws have a field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Theme {
    /// The background of a drawing and of a marker that is hollow.
    pub(crate) background: &'static str,
    /// Text and the main ink of lines, borders and arrows.
    pub(crate) ink: &'static str,
    /// Quieter text, for a secondary label.
    pub(crate) muted: &'static str,
    /// The fill of a node.
    pub(crate) node_fill: &'static str,
    /// The border of a node.
    pub(crate) node_stroke: &'static str,
    /// The fill of a group or a subgraph.
    pub(crate) group_fill: &'static str,
    /// The border of a group.
    pub(crate) group_stroke: &'static str,
    /// The fill of a note.
    pub(crate) note_fill: &'static str,
    /// The border of a note.
    pub(crate) note_stroke: &'static str,
    /// The fill of an alternating row or an inner container.
    pub(crate) surface_alt: &'static str,
    /// The color of a key or a selected item.
    pub(crate) accent: &'static str,
    /// The color of a warning label.
    pub(crate) warning: &'static str,
    /// The fill of a table header or a timeline header.
    pub(crate) header_fill: &'static str,
    /// A light grid line.
    pub(crate) grid: &'static str,
    /// A stronger axis or border line.
    pub(crate) grid_axis: &'static str,
    /// The fill of a section band.
    pub(crate) section_fill: &'static str,
    /// The fill and border of a normal task bar.
    pub(crate) task_fill: &'static str,
    pub(crate) task_stroke: &'static str,
    /// The fill and border of a finished task bar.
    pub(crate) task_done_fill: &'static str,
    pub(crate) task_done_stroke: &'static str,
    /// The fill and border of a critical task bar.
    pub(crate) task_crit_fill: &'static str,
    pub(crate) task_crit_stroke: &'static str,
    /// The fill and border of a finished critical task bar.
    pub(crate) task_crit_done_fill: &'static str,
    pub(crate) task_crit_done_stroke: &'static str,
    /// The fill and border of an active task bar.
    pub(crate) task_active_fill: &'static str,
    pub(crate) task_active_stroke: &'static str,
    /// The fill and border of a milestone.
    pub(crate) milestone_fill: &'static str,
    pub(crate) milestone_stroke: &'static str,
}

impl Theme {
    /// The default theme of Mermaid 12.4.1.
    pub(crate) const fn mermaid_default() -> Theme {
        Theme {
            background: "#ffffff",
            ink: "#28253D",
            muted: "#475569",
            node_fill: "#ffffff",
            node_stroke: "#28253D",
            group_fill: "#F9F9FB",
            group_stroke: "#BDBCCC",
            note_fill: "#fff5ad",
            note_stroke: "#FACC15",
            surface_alt: "#f8fafc",
            accent: "#2563eb",
            warning: "#b45309",
            header_fill: "#f1f5f9",
            grid: "#e2e8f0",
            grid_axis: "#cbd5e1",
            section_fill: "#eef2ff",
            task_fill: "#8a90dd",
            task_stroke: "#534fbc",
            task_done_fill: "#94a3b8",
            task_done_stroke: "#64748b",
            task_crit_fill: "#dc2626",
            task_crit_stroke: "#991b1b",
            task_crit_done_fill: "#fca5a5",
            task_crit_done_stroke: "#b91c1c",
            task_active_fill: "#2563eb",
            task_active_stroke: "#1d4ed8",
            milestone_fill: "#f59e0b",
            milestone_stroke: "#92400e",
        }
    }

    /// The colors of a diagram language that has no oracle theme yet. A
    /// language takes its own values from its own reference renderer, not
    /// from the Mermaid theme.
    pub(crate) const fn weavon_default() -> Theme {
        Theme {
            ink: "#333333",
            node_fill: "#eef2ff",
            node_stroke: "#333333",
            group_fill: "#f8f8f8",
            group_stroke: "#333333",
            note_fill: "#fff8c4",
            note_stroke: "#333333",
            ..Theme::mermaid_default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_theme_holds_the_oracle_values() {
        let theme = Theme::mermaid_default();
        assert_eq!(theme.ink, "#28253D");
        assert_eq!(theme.node_fill, "#ffffff");
        assert_eq!(theme.node_stroke, "#28253D");
        assert_eq!(theme.group_fill, "#F9F9FB");
        assert_eq!(theme.group_stroke, "#BDBCCC");
        assert_eq!(theme.note_fill, "#fff5ad");
        assert_eq!(theme.note_stroke, "#FACC15");
    }

    #[test]
    fn each_color_is_a_hex_value() {
        let theme = Theme::mermaid_default();
        let colors = [
            theme.background,
            theme.ink,
            theme.muted,
            theme.node_fill,
            theme.node_stroke,
            theme.group_fill,
            theme.group_stroke,
            theme.note_fill,
            theme.note_stroke,
            theme.surface_alt,
            theme.accent,
            theme.warning,
            theme.header_fill,
            theme.grid,
            theme.grid_axis,
            theme.section_fill,
            theme.task_fill,
            theme.task_stroke,
            theme.task_done_fill,
            theme.task_done_stroke,
            theme.task_crit_fill,
            theme.task_crit_stroke,
            theme.task_crit_done_fill,
            theme.task_crit_done_stroke,
            theme.task_active_fill,
            theme.task_active_stroke,
            theme.milestone_fill,
            theme.milestone_stroke,
        ];
        for color in colors {
            assert!(
                color.len() == 7
                    && color.starts_with('#')
                    && color[1..].chars().all(|c| c.is_ascii_hexdigit()),
                "{color:?}"
            );
        }
    }
}
