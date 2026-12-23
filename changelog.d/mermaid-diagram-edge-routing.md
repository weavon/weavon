### Changed

- Route every Mermaid diagram edge through its own port on each node side, so arrows and lines never merge on one path.
- Keep a long Mermaid edge in one straight lane outside the intermediate nodes instead of bending through every rank.
- Route an edge that enters or leaves a subgraph around the nodes inside the box.
- Draw a small bridge arc where a Mermaid edge crosses another edge, order the lanes of a rank boundary to keep crossings few, and align a straight chain of nodes in one column.
