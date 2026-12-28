# 0007. Layout input

Status. Accepted. Recorded on 2026-12-09. On that date, the crates `weavon-scene` and `weavon-align` were not on `origin/main`, and their design was in work. This record fixes what each crate owns. The exact rules are in the documents of `weavon-scene` and `weavon-align`.

## Context

A page writer must draw a Word, PowerPoint or Excel source as it looks in the source. The Pandoc document tree has no field for page size, paragraph style, run format or table borders. Filters run between the reader and the writer, and a filter can add, remove or change blocks. So the layout of the source must stay outside the tree. The writer must find the source layout of each block again after the filters ran.

## Decision

### The model

1. The document tree stays as Pandoc gives it. `-t native`, `-t json` and Lua filters see no layout field.
2. The crate `weavon-scene` owns the data model `SceneDoc`. It holds what the source says about layout, for example page setup, paragraph styles, run formats, tables and floats. Its types are format-neutral. One section is one Word section, one slide or one sheet. `SceneDoc` is a typed layer of P2 in [0005](0005-four-planes.md).
3. `SceneDoc` records each top-level block that the reader made, with a hash of its content and its kind, for example paragraph or table. A node of the layout refers to its block by the position of the block in that list. One constructor checks each rule of the model, so a `SceneDoc` that exists is valid.
4. `weavon-scene` holds no alignment code.

### The link

5. The crate `weavon-align` owns the function `link`. After the filters ran, `link` finds the source block of each block of the tree, and gives each tree block its format. It is the alignment arrow between P1 and P2 of [0005](0005-four-planes.md).
6. The documents of `weavon-scene` and `weavon-align` give the exact rules. These are the hash, the alignment, the tie rule and the pairing of blocks that do not match. This record does not repeat them.
7. These results hold for each version of the rules.
   - A block that a filter did not change gets the format of its source block.
   - A block whose text a filter changed keeps the format of its source block, when the kind is the same.
   - A block that a filter added, or a block of a different kind, gets the default format.
   - A source block with no block in the tree is not drawn.
   - With no filter, each block gets the format of its own source block.
   - A source with no `SceneDoc`, for example Markdown, gives the default format to each block.
8. Example. A DOCX source has 4 blocks. A filter replaces block 2 with a bullet list, and adds text to block 4.

   | Source block | Tree block after the filter | Result | Name in the crate today |
   | --- | --- | --- | --- |
   | 1, heading "Scope", style Heading 1 | Heading "Scope" | Style Heading 1 | `Placement::Styled` |
   | 2, paragraph "Old text", style Body | Bullet list | Default format, because the kind is different. Block 2 is not drawn. | `Placement::Default` |
   | 3, table, style Grid | The same table | Style Grid | `Placement::Styled` |
   | 4, paragraph "Note", style Quote | Paragraph "Note: see 3" | Style Quote, because the kind is the same | `Placement::Replaced` |

9. The DOCX writer of today keeps the format of a moved block, because its replay looks up each block by hash alone. That replay moves to `link` in a later step of the Word work. That step adds a test in which a filter moves a block.

## Reasons

- Compat mode must give the same tree as Pandoc. Layout fields in the tree would change `-t native` and `-t json` output and the input of each filter.
- Format-neutral types let one page writer draw a Word, PowerPoint or Excel source with one code path.
- A data model with no alignment code lets each reader fill a `SceneDoc` without the alignment code. The alignment has one owner, `weavon-align`, which can also align the other P2 layers.
- A hash alignment finds each block after a filter moved, removed or added blocks. An index alone points at the wrong block after a filter removes one block.
- The pairing in a gap keeps the format of a paragraph whose text a filter changed. The kind test stops a table from getting the format of a paragraph.
- One alignment rule for each writer gives the same result for the same filter. Two rules give two results for a moved block.
- One constructor that checks each rule means `link` can trust each `SceneDoc` it gets.
- The rules of the link change while the design is in work. A record that names the owners and the results stays true, and the crate documents and their tests hold the rules.

## Rejected options

- **Layout fields in the document tree.** Compat output and filter input would differ from Pandoc.
- **A different layout model for each source format.** Each page writer would need code for each format.
- **`link` in `weavon-scene`.** Each reader that fills a `SceneDoc` would also build the alignment code, and the alignment of P1 and P2 would have two owners.
- **A link by block index only.** A filter that removes one block moves each later style to the wrong block.
- **A link by hash only, with no order.** Two blocks with the same text have the same hash, so the link could pick the wrong one. The alignment keeps the order.
- **The full link rule in this record.** The record and the crate documents would give two versions of one rule.

## Later records

A later record decides whether `link` aligns the inlines inside a block, so that a format of a word can follow a change of the block.
