### Fixed

- Route long Mermaid edges through the gaps between groups so they do not loop outside the diagram or cross group titles.
- Keep Mermaid edge labels off other edges.
- Order ports on a node side by the lane of a long edge, so return edges do not cross forward edges inside a group.

### Changed

- Draw Mermaid edge labels with the light, translucent, borderless background of the reference renderer.
- Increase the rank gap around grouped Mermaid diagrams, so edge labels and lines fit above group titles.
- Keep edge labels of a grouped Mermaid diagram inside their group and align each set of labels on a shared row or column.
- Wrap long Mermaid edge labels so they do not widen the drawing.
