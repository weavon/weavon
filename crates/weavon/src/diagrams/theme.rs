//! The colors of the built-in diagram themes.
//!
//! A theme is a versioned fact, not a permanent constant. The values come
//! from the themes of the oracle, Mermaid 12.4.1, read from the reference
//! SVGs of the visual oracle. A new oracle version can change them, so a
//! change of a value is a deliberate update with a new renderer version.

/// Declares [`Theme`]. The values of a field are the colors of the default, the
/// dark, the forest and the neutral theme of Mermaid 12.4.1.
macro_rules! themes {
    ($($(#[$doc:meta])* $field:ident: [$($color:literal),+];)+) => {
        /// A named set of colors for drawing one diagram.
        ///
        /// The fields name a purpose, not a Mermaid variable. Only the purposes
        /// that Weavon draws have a field.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub(crate) struct Theme {
            $($(#[$doc])* pub(crate) $field: &'static str,)+
            /// Whether this theme uses the default Mermaid "neo" look, which cycles
            /// through [`NEO_PALETTE`] for nodes, actors and clusters.
            pub(crate) neo: bool,
        }

        impl Theme {
            /// Reads the colors from one text, because a constant `Theme` needs a
            /// relocated pointer for each color.
            fn mermaid_column(index: usize, neo: bool) -> Theme {
                const COLORS: &str = concat!($($($color),+),+);
                let mut start = 7 * index;
                let mut next = || {
                    let color = COLORS.get(start..start + 7).unwrap_or_default();
                    start += 4 * 7;
                    color
                };
                Theme { $($field: next(),)+ neo }
            }
        }
    };
}

themes! {
    /// The background of a drawing and of a marker that is hollow.
    background: ["#ffffff", "#1f2020", "#e8e8e8", "#ffffff"];
    /// Text and the main ink of lines, borders and arrows.
    ink: ["#28253D", "#cccccc", "#000000", "#000000"];
    /// Quieter text, for a secondary label.
    muted: ["#475569", "#878787", "#5d5d5d", "#666666"];
    /// The fill of a node.
    node_fill: ["#ffffff", "#1f2020", "#cde498", "#eeeeee"];
    /// The border of a node.
    node_stroke: ["#28253D", "#cccccc", "#13540c", "#999999"];
    /// The fill of a group or a subgraph.
    group_fill: ["#F9F9FB", "#474949", "#cdffb2", "#fcfcfc"];
    /// The border of a group.
    group_stroke: ["#BDBCCC", "#757676", "#6eaa49", "#707070"];
    /// The fill of a note.
    note_fill: ["#fff5ad", "#474949", "#fff5ad", "#666666"];
    /// The border of a note.
    note_stroke: ["#FACC15", "#2f2f2f", "#6eaa49", "#999999"];
    /// The fill of an alternating row or an inner container.
    surface_alt: ["#f8fafc", "#585858", "#e8e8e8", "#ffffff"];
    /// The color of a key or a selected item.
    accent: ["#2563eb", "#81B1DB", "#6eaa49", "#707070"];
    /// The color of a warning label.
    warning: ["#b45309", "#E83737", "#ff0000", "#dd4422"];
    /// The fill of a table header or a timeline header.
    header_fill: ["#f1f5f9", "#585858", "#e8e8e8", "#ffffff"];
    /// A light grid line.
    grid: ["#e2e8f0", "#d3d3d3", "#d3d3d3", "#e6e6e6"];
    /// A stronger axis or border line.
    grid_axis: ["#cbd5e1", "#d3d3d3", "#d3d3d3", "#e6e6e6"];
    /// The fill of a section band.
    section_fill: ["#eef2ff", "#b4ac76", "#6eaa49", "#bdbdbd"];
    /// The fill and border of a normal task bar.
    task_fill: ["#8a90dd", "#595c5c", "#487e3a", "#707070"];
    task_stroke: ["#534fbc", "#ffffff", "#13540c", "#575757"];
    /// The fill and border of a finished task bar.
    task_done_fill: ["#94a3b8", "#d3d3d3", "#d3d3d3", "#bbbbbb"];
    task_done_stroke: ["#64748b", "#808080", "#808080", "#666666"];
    /// The fill and border of a critical task bar.
    task_crit_fill: ["#dc2626", "#E83737", "#ff0000", "#dd4422"];
    task_crit_stroke: ["#991b1b", "#E83737", "#ff8888", "#b1361b"];
    /// The fill and border of a finished critical task bar.
    task_crit_done_fill: ["#fca5a5", "#d3d3d3", "#d3d3d3", "#bbbbbb"];
    task_crit_done_stroke: ["#b91c1c", "#E83737", "#ff8888", "#b1361b"];
    /// The fill and border of an active task bar.
    task_active_fill: ["#2563eb", "#81B1DB", "#cde498", "#eeeeee"];
    task_active_stroke: ["#1d4ed8", "#ffffff", "#13540c", "#575757"];
    /// The fill and border of a milestone.
    milestone_fill: ["#f59e0b", "#f59e0b", "#f59e0b", "#f59e0b"];
    milestone_stroke: ["#92400e", "#92400e", "#92400e", "#92400e"];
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
    pub(crate) fn mermaid_default() -> Theme {
        Theme::mermaid_column(0, true)
    }

    /// The dark theme of Mermaid 12.4.1.
    ///
    /// The node, group, note and Gantt colors are its CSS values.
    /// `muted` is the ink mixed toward the background, and `accent`,
    /// `warning`, `header_fill` and `surface_alt` reuse its primary blue,
    /// critical red and surface. The milestone marker has no Mermaid
    /// counterpart and keeps the default gold.
    pub(crate) fn mermaid_dark() -> Theme {
        Theme::mermaid_column(1, false)
    }

    /// The forest theme of Mermaid 12.4.1. The same derivation as
    /// [`Theme::mermaid_dark`].
    pub(crate) fn mermaid_forest() -> Theme {
        Theme::mermaid_column(2, false)
    }

    /// The neutral theme of Mermaid 12.4.1. The same derivation as
    /// [`Theme::mermaid_dark`].
    pub(crate) fn mermaid_neutral() -> Theme {
        Theme::mermaid_column(3, false)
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
    pub(crate) fn weavon_default() -> Theme {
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
