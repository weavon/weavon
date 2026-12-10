### Fixed

- The Muse reader reads `<class>` tags as spans with classes and `<math>` tags as inline math.
- The Muse reader splits `<verbatim>` text into words, and the text of a bare link such as `[[a b]]` is one word, as in Pandoc.
- A Muse table cell keeps a `|` that is inside closed markup, such as `<verbatim>a | b</verbatim>` or `[[a | b]]`.
