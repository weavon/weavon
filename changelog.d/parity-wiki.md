### Fixed

- Escape Jira characters, emoticons and citation marks by the text on both sides of them, as Pandoc does. This includes inline code and link labels.
- Write Jira links, image descriptions, panels, nested lists, tables and notes as Pandoc writes them.
- Keep the blank lines between MediaWiki blocks as Pandoc does, and add no line break after `<references />` or after a last block of plain text, code or a quotation.
- Write the classes of a MediaWiki image, and select the first class that names a highlight language.
- Escape only `**`, `//` and `__` in DokuWiki text, also in text that holds an address.
- Write the second line break before a list in a definition in a DokuWiki table cell.
- Write DokuWiki figure captions, line breaks in cells and `<WRAP>` items as Pandoc writes them.
- Read centered, colored and commented TikiWiki text, `~hs~` and character codes such as `~65~` as Pandoc reads them.
- Read the attributes of a TikiWiki `{img}` tag as Pandoc reads them.
- Write nested DokuWiki, MediaWiki, XWiki and ZimWiki lists in less time, and check the size of the output while Weavon writes each list.
