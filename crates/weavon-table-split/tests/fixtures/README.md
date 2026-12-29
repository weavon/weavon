# Test fixtures

Each file has the word positions and the drawn lines of a part of one page. The pages are statistical releases of the Board of Governors of the Federal Reserve System. They are works of the United States government and are in the public domain (17 U.S.C. 105).

| File | Release | Part |
| --- | --- | --- |
| `g17_summary.tsv` | G.17, Industrial Production and Capacity Utilization, December 16, 2026, page 1 | Both summary tables |
| `g17_note.tsv` | The same page | The note below the tables |
| `h8_percent_change.tsv` | H.8, Assets and Liabilities of Commercial Banks in the United States, December 18, 2026, page 2 | Table 1 and the note below it |

The format is the input format of `examples/page_tables.rs`. All positions are in points from the top left corner of the page.
