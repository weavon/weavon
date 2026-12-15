# 0014. How diagram text is measured

Status. Accepted. Recorded and accepted on 2026-12-15.

## Context

The SVG output of a diagram declares only `font-family="sans-serif"`. The viewer chooses the font, so the exact width of a label is unknown where Weavon draws it. The width still decides the size of each node, the space between ranks, the pill of an edge label and the bounds of the canvas. A wrong width gives overlapping labels or a clipped drawing.

The first measurement added a fixed width for each character class: 4.5 pixels for narrow ASCII, 12 for wide ASCII, 9 for an uppercase letter or a digit, 7.8 for another ASCII character and 14 for every other character. CJK text, emoji and combining marks came out wrong.

## Decision

1. Text measurement stays font-independent and deterministic. Weavon embeds no font and reads no system font, so the sandbox, the C library and the WebAssembly build keep the same results.
2. `text_width` in `crates/weavon/src/diagrams/svg.rs` is the one entry point of the measurement.
3. The width of one character at the default font size is:
   - 0 for a combining mark, a variation selector or a zero-width control character;
   - one em for a wide character, for example CJK, Hangul, kana or emoji;
   - the measured advance width for a printable ASCII character;
   - 0.6 em for every other character.
4. The ASCII table holds the advance width of each printable ASCII character at 14 pixels in `sans-serif`, measured in Chromium with a fixed HTML page.
5. The result is calibrated against the oracle, Mermaid 12.4.1. On 88 labels of the diagram corpus at 14 pixels, the estimate is on average 0.6 percent wider than the browser and at most 2.6 percent wider. It is never narrower.

## Reasons

- The font of the viewer is unknown. Without an embedded font only an estimate is possible, so the estimate should be a good one and should err wide rather than narrow. A label that is too wide leaves space; a label that is too narrow overlaps its neighbour.
- The width per character is data, not a guess. A measured table costs 95 numbers and follows the browser for the common case.
- A few character classes cover the rest of Unicode without a font dependency: combining marks take no space, and a CJK character or an emoji is about one em.
- The calibration gives a number for the error instead of a claim. The estimate is never narrower on the corpus, which is the safe direction.
- One entry point keeps the measurement in one place, also when a later record adds a user-selectable font or a different font size.

## Rejected options

- **Embed a font in each SVG.** The output grows by hundreds of kilobytes, and each document would change its appearance.
- **Read the system font.** The result would depend on the machine, and it would break the sandbox and the WebAssembly build.
- **Depend on `weavon-font` only for the measurement.** That pulls the font parser and font files into the diagram path, and the result is still an estimate, because the viewer's font is still unknown.
- **Keep the first character-class heuristic.** Its error for CJK and emoji is visible, and it had no measurement.
