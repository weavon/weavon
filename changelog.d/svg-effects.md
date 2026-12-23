### Added

- SVG pictures that Weavon converts to PNG show their `<mask>` and `<filter>` effects and the PNG and JPEG files that an `<image>` element embeds as a `data:` URI. The filter primitives are `feGaussianBlur`, `feDropShadow`, `feOffset`, `feColorMatrix`, `feFlood`, `feComposite`, `feMerge` and `feBlend` in its normal mode. An element whose filter has another primitive is drawn without the filter, and the warning `W_SVG_FEATURE_UNSUPPORTED` names it.
- An SVG `<clipPath>` with `clipPathUnits="objectBoundingBox"` clips groups and text.
- The library crate `weavon-vector` has `parse_svg_with_effects` and `emit_pdf_with_effects`, which write masks, filters and images as PDF XObjects.

### Changed

- An SVG picture with an embedded image that is larger than its place shows the mean of the image pixels.
