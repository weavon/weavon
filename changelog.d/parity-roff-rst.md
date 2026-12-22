### Fixed

- Write `man` and `ms` output that matches Pandoc for blocks in table cells, table captions, nested lists, nested font styles, notes, line wrapping and the space at the end of a sentence.
- Write `rst` output that matches Pandoc for blocks in table cells, column widths, column and row spans, nested lists, headings in other blocks, nested inline markup, notes, reference links, images and the title block.
- Write one line for each row of an `rst` table that has no columns, as Pandoc does.
- Apply the output size limit and the time limit to `man`, `ms` and `rst` output, also in tables and in nested inline markup.
- Count an `rst` table as two levels of the nesting depth limit.
