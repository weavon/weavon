# 0015. The theme of diagram output

Status. Accepted. Recorded and accepted on 2026-12-15.

## Context

The colors of a diagram were constants in two places: four values in `svg.rs` and many literals in the eight diagram modules. The same purpose had different values in different diagrams. Mermaid has a theme system, and a user can set `theme` or `themeVariables` in front matter or in an `%%{init}%%` directive. Weavon discards those settings today.

A theme value is also a fact about one version of the oracle. Mermaid 12.4.1 draws its default look with `#28253D` as ink, `#ffffff` as node fill, `#F9F9FB` and `#BDBCCC` for a group, and `#fff5ad` and `#FACC15` for a note. A later Mermaid version can change them.

## Decision

1. `Theme` in `crates/weavon/src/diagrams/theme.rs` is one type of named color roles, for example `ink`, `node_fill`, `group_fill`, `note_fill`. A role names a purpose, not a Mermaid variable. The type holds only the purposes that Weavon draws.
2. `Theme::mermaid_default()` holds the values of the default theme of Mermaid 12.4.1, read from the reference SVGs of the visual oracle. A comment records the version. A change of a value is a deliberate update with a new renderer version.
3. A theme belongs to a diagram language. `render_diagram_svg` selects it by kind: Mermaid uses the Mermaid theme, and DOT and D2 use `Theme::weavon_default()`, their earlier palette. A language takes its own values from its own reference renderer, never from the Mermaid theme.
4. The drawing code has no color literal. `Svg` holds the theme of its drawing, and each shape reads a role from it.
5. The theme is passed explicitly. A renderer receives a `&Theme`, and `Svg::new` takes it. There is no global mutable theme, so two drawings can use different themes.
6. User styles are not part of `Theme`. `classDef`, `style` and `themeVariables` become a separate style map and configuration. A style statement wins over a user theme, and a user theme wins over the built-in theme.
7. The theme changes output bytes, so the renderer version changes with it and the cache key covers the version.

## Reasons

- One source for each color removes the differences between diagrams with the same purpose.
- A theme for each language keeps the values honest. The Mermaid palette is a fact about Mermaid, and it says nothing about what a DOT or a D2 diagram should look like.
- A role name shows the intent in the code, and a new built-in theme is a new value set instead of edits across eight modules.
- An explicit value keeps the scope visible and makes two themes in one process possible, for a test or a server request.
- The values come from the oracle, so the comparison is measurable and not a taste.
- The set of roles stays small, so the code is simple.

## Rejected options

- **Keep the constants and only change their values.** The literals stay in eight modules, and a user theme has no place to go.
- **A global `static` theme.** Two drawings could not use different themes, and a test could not compare two themes.
- **All `themeVariables` of Mermaid.** Most of them have no meaning for the flat SVG of Weavon.
- **An embedded CSS theme in each SVG.** The output grows, and the attributes of the shapes repeat the same information.
