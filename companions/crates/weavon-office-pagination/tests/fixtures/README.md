# Pages of Word for Windows

`word_pages.tsv` has the paragraph settings, the line heights and the line positions of seven documents. The positions come from PDF files that Word for Windows exported. The file has no text of the documents.

The documents and the PDF files are in the data set [osolmaz/neurotic_docx_bench-word-win](https://huggingface.co/datasets/osolmaz/neurotic_docx_bench-word-win), which has the licence ODC-By-1.0.

| Row | Fields |
| --- | --- |
| `document` | compatibility mode, `doNotUseHTMLParagraphAutoSpacing` |
| `section` | start, page width, page height, top margin, bottom margin, header end, footer end, measured |
| `paragraph` | before, after, style, list, `keepNext`, `keepLines`, `pageBreakBefore`, `widowControl`, `contextualSpacing` |
| `line` | kind, height above the baseline, height, height of the text, page, baseline |
| `unknown` | none, because the script could not measure the block |

Lengths are in points. Pages count from zero.
