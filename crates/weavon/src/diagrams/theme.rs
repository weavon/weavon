//! The colors of the built-in diagram themes.
//!
//! A theme is a versioned fact, not a permanent constant. The values come
//! from the themes of the oracle, Mermaid 12.4.1, read from the reference
//! SVGs of the visual oracle. A new oracle version can change them, so a
//! change of a value is a deliberate update with a new renderer version.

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
    /// Whether this theme uses the default Mermaid "neo" look, which cycles
    /// through [`NEO_PALETTE`] for nodes, actors and clusters.
    pub(crate) neo: bool,
}

/// The twelve fill and border colors of the default Mermaid 12.4.1 "neo"
/// look, packed back to back as 7-byte hex pairs.
const NEO_PALETTE_BYTES: &str = concat!(
    "#FDF4FF#E879F9",
    "#F0FDFA#2DD4BF",
    "#FFF7ED#FB923C",
    "#ECFEFF#22D3EE",
    "#F0FDF4#4ADE80",
    "#F5F3FF#A78BFA",
    "#FEF2F2#F87171",
    "#FEFCE8#FACC15",
    "#EEF2FF#818CF8",
    "#F7FEE7#A3E635",
    "#F0F9FF#38BDF8",
    "#FFF1F2#FB7185",
);
const NEO_PALETTE_LEN: usize = 12;

impl Theme {
    /// The colors of item `index` in the default "neo" look. Returns `None`
    /// for the classic themes and for non-Mermaid languages.
    pub(crate) fn neo_color(&self, index: usize) -> Option<(&'static str, &'static str)> {
        if !self.neo {
            return None;
        }
        let start = (index % NEO_PALETTE_LEN) * 14;
        Some((
            NEO_PALETTE_BYTES.get(start..start + 7)?,
            NEO_PALETTE_BYTES.get(start + 7..start + 14)?,
        ))
    }

    pub(crate) fn box_colors(&self, index: usize) -> (&'static str, &'static str, &'static str) {
        match self.neo_color(index) {
            Some((fill, stroke)) => (fill, fill, stroke),
            None => (self.background, self.node_fill, self.ink),
        }
    }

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
            neo: true,
        }
    }

    /// The dark theme of Mermaid 12.4.1.
    ///
    /// The node, group, note and Gantt colors are its CSS values.
    /// `muted` is the ink mixed toward the background, and `accent`,
    /// `warning`, `header_fill` and `surface_alt` reuse its primary blue,
    /// critical red and surface. The milestone marker has no Mermaid
    /// counterpart and keeps the default gold.
    pub(crate) const fn mermaid_dark() -> Theme {
        Theme {
            background: "#1f2020",
            ink: "#cccccc",
            muted: "#878787",
            node_fill: "#1f2020",
            node_stroke: "#cccccc",
            group_fill: "#474949",
            group_stroke: "#757676",
            note_fill: "#474949",
            note_stroke: "#2f2f2f",
            surface_alt: "#585858",
            accent: "#81B1DB",
            warning: "#E83737",
            header_fill: "#585858",
            grid: "#d3d3d3",
            grid_axis: "#d3d3d3",
            section_fill: "#b4ac76",
            task_fill: "#595c5c",
            task_stroke: "#ffffff",
            task_done_fill: "#d3d3d3",
            task_done_stroke: "#808080",
            task_crit_fill: "#E83737",
            task_crit_stroke: "#E83737",
            task_crit_done_fill: "#d3d3d3",
            task_crit_done_stroke: "#E83737",
            task_active_fill: "#81B1DB",
            task_active_stroke: "#ffffff",
            milestone_fill: "#f59e0b",
            milestone_stroke: "#92400e",
            neo: false,
        }
    }

    /// The forest theme of Mermaid 12.4.1. The same derivation as
    /// [`Theme::mermaid_dark`].
    pub(crate) const fn mermaid_forest() -> Theme {
        Theme {
            background: "#e8e8e8",
            ink: "#000000",
            muted: "#5d5d5d",
            node_fill: "#cde498",
            node_stroke: "#13540c",
            group_fill: "#cdffb2",
            group_stroke: "#6eaa49",
            note_fill: "#fff5ad",
            note_stroke: "#6eaa49",
            surface_alt: "#e8e8e8",
            accent: "#6eaa49",
            warning: "#ff0000",
            header_fill: "#e8e8e8",
            grid: "#d3d3d3",
            grid_axis: "#d3d3d3",
            section_fill: "#6eaa49",
            task_fill: "#487e3a",
            task_stroke: "#13540c",
            task_done_fill: "#d3d3d3",
            task_done_stroke: "#808080",
            task_crit_fill: "#ff0000",
            task_crit_stroke: "#ff8888",
            task_crit_done_fill: "#d3d3d3",
            task_crit_done_stroke: "#ff8888",
            task_active_fill: "#cde498",
            task_active_stroke: "#13540c",
            milestone_fill: "#f59e0b",
            milestone_stroke: "#92400e",
            neo: false,
        }
    }

    /// The neutral theme of Mermaid 12.4.1. The same derivation as
    /// [`Theme::mermaid_dark`].
    pub(crate) const fn mermaid_neutral() -> Theme {
        Theme {
            background: "#ffffff",
            ink: "#000000",
            muted: "#666666",
            node_fill: "#eeeeee",
            node_stroke: "#999999",
            group_fill: "#fcfcfc",
            group_stroke: "#707070",
            note_fill: "#666666",
            note_stroke: "#999999",
            surface_alt: "#ffffff",
            accent: "#707070",
            warning: "#dd4422",
            header_fill: "#ffffff",
            grid: "#e6e6e6",
            grid_axis: "#e6e6e6",
            section_fill: "#bdbdbd",
            task_fill: "#707070",
            task_stroke: "#575757",
            task_done_fill: "#bbbbbb",
            task_done_stroke: "#666666",
            task_crit_fill: "#dd4422",
            task_crit_stroke: "#b1361b",
            task_crit_done_fill: "#bbbbbb",
            task_crit_done_stroke: "#b1361b",
            task_active_fill: "#eeeeee",
            task_active_stroke: "#575757",
            milestone_fill: "#f59e0b",
            milestone_stroke: "#92400e",
            neo: false,
        }
    }

    /// The theme of a Mermaid theme name, if it is one that Weavon draws.
    pub(crate) fn mermaid(name: &str) -> Option<Theme> {
        Some(weavon_ast::match_name! { name,
            "default" => Theme { neo: false, ..Theme::mermaid_default() },
            "dark" => Theme::mermaid_dark(),
            "forest" => Theme::mermaid_forest(),
            "neutral" => Theme::mermaid_neutral(),
            _ => return None,
        })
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
            neo: false,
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
        for theme in [
            Theme::mermaid_default(),
            Theme::mermaid_dark(),
            Theme::mermaid_forest(),
            Theme::mermaid_neutral(),
            Theme::weavon_default(),
        ] {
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

    #[test]
    fn a_mermaid_theme_name_selects_its_values() {
        let default = Theme::mermaid("default").expect("default theme");
        assert!(!default.neo);
        assert_eq!(default.ink, Theme::mermaid_default().ink);
        assert!(Theme::mermaid_default().neo);
        assert_eq!(Theme::mermaid("dark"), Some(Theme::mermaid_dark()));
        assert_eq!(Theme::mermaid("forest"), Some(Theme::mermaid_forest()));
        assert_eq!(Theme::mermaid("neutral"), Some(Theme::mermaid_neutral()));
        assert_eq!(Theme::mermaid("bogus"), None);
        assert_ne!(
            Theme::mermaid_dark().node_fill,
            Theme::mermaid_default().node_fill
        );
    }

    #[test]
    fn the_neo_palette_cycles_through_twelve_colors() {
        let theme = Theme::mermaid_default();
        assert_eq!(theme.neo_color(0), Some(("#FDF4FF", "#E879F9")));
        assert_eq!(theme.neo_color(11), Some(("#FFF1F2", "#FB7185")));
        assert_eq!(theme.neo_color(12), theme.neo_color(0));
        assert_eq!(Theme::mermaid_dark().neo_color(0), None);
        assert_eq!(Theme::weavon_default().neo_color(0), None);
        for index in 0..NEO_PALETTE_LEN {
            let (fill, stroke) = theme.neo_color(index).expect("neo color");
            for color in [fill, stroke] {
                assert!(
                    color.len() == 7
                        && color.starts_with('#')
                        && color[1..].chars().all(|c| c.is_ascii_hexdigit()),
                    "{color:?}"
                );
            }
        }
    }
}
