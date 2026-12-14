### Fixed

- Skip a Beamer overlay that names one mode, such as `\item<handout>`, in LaTeX input, as Pandoc does.
- Keep a definition in a citation option, in a `\cites` note in parentheses, or in a description term after the command in LaTeX input, as Pandoc does. A definition in the label of an `itemize` or `enumerate` item still ends with the label.
- Keep the begin code of a `\NewDocumentEnvironment` environment in LaTeX input when the begin code is a bracket group and the body is empty, as Pandoc does.
- Write no blank line after a Jira list item that ends in display math. Escape a math run and adjacent text as one text, and separate words only at the ASCII space, as Pandoc does.
- Split the text of a PPTX SmartArt node into words at ASCII white space, and drop an item with no words, as Pandoc does. In compat mode, drop a group whose title has no words.
- Keep the text of a DOCX note paragraph in its note when the chosen tracked changes remove its paragraph mark, as Pandoc does. Before, the text went to the next paragraph of the body.
