# 0005. Four planes

Status. Accepted. Recorded on 2026-12-09.

## Context

Weavon reads and writes text formats, office formats and PDF. Each kind of format holds a document at a different level. Markdown holds structure. A Word file holds structure and page layout. A PDF holds positioned glyphs inside file objects. Code that mixes these levels in one model is hard to test, and each new format adds special cases to it. A plane is one level of this kind, with its own model.

## Decision

### The planes

1. Weavon has four planes. P0 Runtime is under the other three planes.

   | Plane | What it holds | Model in the code |
   | --- | --- | --- |
   | P0 Runtime | System access, limits and deadlines for each other plane | `Context`, `Host` and `Limits` in `weavon-core` |
   | P6 Objects | The objects of a file container, for example the objects of a PDF file and their signatures | `weavon-cos` and `weavon-trust` of [0006](0006-crates.md) |
   | P3 Scene | Positioned pages, with each glyph, line and image at its place on a page | `weavon-pages` of [0006](0006-crates.md) |
   | P1 Semantic Tree, with P2 Typed Layers | P1 is the document tree. P2 is the typed data beside the tree that the tree cannot hold, for example source spans and source layout | P1 is `weavon_ast::Pandoc`. P2 is `SpanTable`, `OfficeShadow` and `SceneDoc` of [0007](0007-layout-input.md) |

2. There is no fifth document model. A new feature uses one of the planes, or it adds a typed layer to P2.
3. The scene types of `weavon-vector` are a drawing format for SVG images inside P3. They are not a document model. `weavon-layout` lays out lines of text for the text writers. It is a helper of the writers and not a plane.
4. Today `weavon-core` depends on `weavon-ast`, and it holds the P2 tables `SpanTable` and `OfficeShadow`. So in the crates, P0 is not fully under P1 and P2 yet.

The runtime also owns two contracts. `weavon-companion-ipc` checks frames and companion sessions. The CLI owns the child process and injects the service into a server. `weavon-folio` draws terminal frames. The CLI chooses when the terminal can show them. Neither contract converts a document between planes.

### The arrows

5. These five arrows connect the planes. One crate owns each arrow. Each pair of a From plane and a To plane has one owner, and the check fails on a second owner.

   | Arrow | From | To | Owner |
   | --- | --- | --- | --- |
   | Typesetting | P1, P2 | P3 | `weavon-typeset` |
   | Understanding | P3 | P1 | `weavon-understand` |
   | Alignment | P1 | P2 | `weavon-align` |
   | PDF reading | P6 | P3 | `weavon-pdf` |
   | PDF writing | P3 | P6 | `weavon-pdf` |

6. There is no arrow from P6 to P1. The structure tree of a tagged PDF goes into P3 as annotations. Each positioned run keeps its page and its marked-content identifier (MCID), and P3 holds the structure elements that refer to them. `weavon-understand` uses this structure when it is present, and the geometry of the page when it is absent.

### The admission rule for a new arrow

7. A new arrow needs three things in one change. These are a row in the arrow table of this record, a row in [0006](0006-crates.md) for the owner crate, and a pass of `tools/adr/check_crates.py`.
8. The check finds each crate in layers 0, 1 and 2 of [0006](0006-crates.md) that reaches the model crates of two planes. Such a crate must own an arrow between those two planes in the arrow table, or the check fails. For a planned crate with no folder, the check reads its allowed dependencies. A script host, the library `weavon` and a program join all planes by their role, so this rule does not apply to layers 3, 4 and 5. The check reads these model crates.

   | Plane | Model crate |
   | --- | --- |
   | P0 | `weavon-core` |
   | P1 | `weavon-ast` |
   | P2 | `weavon-scene` |
   | P3 | `weavon-pages` |
   | P6 | `weavon-cos` |

9. A crate reaches each model crate on a path of dependencies from the crate. The path stops at an arrow owner, because the output of that crate crosses by its arrow. The path also stops at a P0 crate, and P0 counts as no plane. Each plane uses P0, and item 4 states the link of `weavon-core` to the tree as a known gap.
10. An entry of the allowlist of [0006](0006-crates.md) from a crate to a model crate removes that model crate from the reach of the crate. An example is the entry of `weavon-pdf` for the tree.
11. For this rule, P1 and P2 count as one plane, because P2 lives beside the tree. A reader that fills the tree and a `SceneDoc` owns no arrow.

## Reasons

- Each plane has one model, so a test of one plane needs no other plane.
- The document tree stays as Pandoc gives it. Compat mode, `-t json` and Lua filters see the same tree as Pandoc. Data that the tree cannot hold goes into P2 and not into the tree.
- A fifth model would need its own readers, writers and tests. Each feature would have to say which model it uses.
- P0 under each plane keeps system access in one place. So `--sandbox`, the C library, the server and the WebAssembly module stay safe in each plane. A record that hides the current dependency of `weavon-core` on `weavon-ast` would state a border that the code does not have.
- A PDF reader needs P6 to P3, and a PDF writer needs P3 to P6. `weavon-pdf` is the adapter between PDF bytes and the planes, so it owns both arrows and no new crate is necessary.
- A structure element of a tagged PDF refers to marked content in a page content stream (ISO 32000-1, 14.7.4). That content is P3 data. With one owner of P3 to P1, a tagged PDF and an untagged PDF get the same block assembly.
- A rule that only a document states drifts from the code. The check finds a crate that crosses two planes with no arrow.

## Rejected options

- **One model for all formats, with layout fields in the document tree.** The tree would differ from the Pandoc tree, and compat output would change.
- **A separate document model for each output format.** Each format pair would need its own conversion code.
- **System access in each plane.** A plane could read a file or the clock without the limits of `Host`.
- **An arrow from P6 to P1 for tagged PDF.** It would give tagged and untagged PDF two different paths to the tree.
- **New crates for the two P6 arrows.** `weavon-pdf` already holds both directions, and the owner settled the crate names.
- **An arrow with no owner crate, or with two owners.** Each owner would cross the same planes with its own rules.

## Later records

A later record decides how `weavon-core` splits, so that P0 has no dependency on P1 and the P2 tables leave P0.
