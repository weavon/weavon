### Fixed

- Read the option of a raw TeX command in Markdown on to a `]` in a later paragraph, as Pandoc does (#604).
- End the option of a raw TeX command in Markdown at the first `]` outside a brace group and a comment, as Pandoc does (#604).
- Read a `[` after a raw TeX command such as `\textbf` in Markdown as its argument, as Pandoc does (#604).
