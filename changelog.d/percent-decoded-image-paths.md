### Fixed

- Find a local image whose path has a space or an escape such as `%20`, for example `![](<./截图/Split Images_工单/1.png>)`, in each output format. DOCX, ODT, PPTX, RTF, FB2 and `--extract-media` read the decoded name like Pandoc, and a warning about a missing image names the decoded file (#271).
- Write the decoded image path in Typst, ConTeXt and Texinfo output, so `a%20b.png` becomes `a b.png` like Pandoc.
- Read the path of a `file:` image URL in each format. Compat mode keeps its escapes like Pandoc, and native mode decodes them.
