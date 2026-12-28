### Fixed

- Warn with `W_DIAGRAM_FALLBACK` when a D2 diagram uses an unknown shape or direction, or a DOT diagram uses an unknown shape, edge style, edge direction or `rankdir`, and keep drawing the fallback that the warning names.
- Replace the DOT label escapes `\N`, `\G`, `\E`, `\H` and `\T` with the node, graph, edge, head and tail names.
