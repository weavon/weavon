# weavon-drawingml

This library evaluates DrawingML shapes, charts, and SmartArt in memory. It uses `no_std`, `alloc`, and `weavon-base`. The caller owns package access, fonts, and the resource budget.

```rust
use weavon_drawingml::{ThemePalette, default_fuel, evaluate_shape_xml};

let drawing = evaluate_shape_xml(
    "<a:prstGeom prst='ellipse'/>",
    (914_400, 457_200),
    &ThemePalette::default(),
    &mut default_fuel(),
).unwrap();
assert_eq!(drawing.bounds_emu, [0, 0, 914_400, 457_200]);
```

## Input and output

- `evaluate_shape_xml` accepts a geometry, shape properties, a picture, a shape, or a group. `presets::names` lists the 187 names. `presets::adjustments` returns defaults and handle limits at the requested size. Guides use finite floating point registers until the evaluator emits coordinates. Shape text includes Word text boxes, paragraph breaks, group rotation and explicit body insets. Gradients use the first stop and patterns use the foreground color.
- `ThemePalette::from_xml` reads the color scheme. Use `apply_xml` to apply a separate color map.
- `evaluate_chart_xml` uses cached series data and a caller's `LabelMeasurer`. It lays out bars, columns, lines, areas, scatter plots, bubbles, pies, doughnuts, and combinations. For 3D bars, lines, areas and pies it lays out the corresponding flat chart. Date axes use workbook serial dates and calendar increments. Blank values can leave gaps, plot as zero or connect adjacent points. Each `ChartBox` has a role and an ID. Mark IDs give the group, series, and cache index in that order.
- `evaluate_smartart` prefers the supplied drawing cache. With a data model, each cached node must match once by model ID or document position, including its text. A stale flag or a mismatch selects layout from the data and layout parts. The solver handles linear, snake, hierarchy, cycle, pyramid, connector, and composite arrangements.
- `PartLookup` defines the host interface for resolving relationships. The evaluation functions take the resolved XML directly.

Rectangles are `[x, y, width, height]` in EMU. A point is 12,700 EMU. The origin is at the top left. Positive rotation is clockwise in units of 1/60,000 degree. Image crops use `[left, top, right, bottom]` UV edges in hundred-thousandths. Word wrap points use a 21,600 by 21,600 grid. For separate contours, the wrap polygon encloses the group. A single enclosing contour retains its concavities.

Use one `Fuel` for a document. The default permits 134,217,728 allocation bytes, 150,000,000 steps, and a depth of 64. Each shape permits 2,048 guides and 16,384 path commands. A chart permits 4,096 points across its series. Groups can nest 32 levels. SmartArt allows up to 4,096 points and 4,096 links.

## Preset data

[ECMA-376 Part 1, fifth edition](https://ecma-international.org/publications-and-standards/standards/ecma-376/) supplies the geometry definitions, strict schema and preset RGB values. System colors prefer the saved `lastClr` and otherwise use a fixed light theme palette. Run `python3 tools/presets.py "$ARCHIVE"` with the original Part 1 ZIP and `pdftotext` to regenerate the Rust tables. Normal builds use the checked-in tables offline.

The geometry archive repeats `upDownArrow` and omits `upArrow`. The generator reflects `downArrow` vertically and checks the names against the schema. It also restores the top and right text guides of `pie` to their respective axes.
