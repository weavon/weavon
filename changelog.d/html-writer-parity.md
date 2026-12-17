### Fixed

- The HTML writer gives a section number to a heading at any depth. A section number that is longer than the output limit stops the write with an error.
- The HTML writer can break a line at one space inside an attribute name, as Pandoc does.
- The HTML writer reports the warnings of the heading text before the warnings of the heading attributes.
- The HTML writer reports the warnings of the figure attributes before the warnings of the figure content. It reports the warnings of the attributes of a div with `wrapper="1"` after the warnings of the block in it, and the warnings of the attributes of a table cell after the warnings of its content.
- The text of a code block without attributes no longer counts when the HTML writer decides a line break in the start tag of a table cell. The output is the same as the output of Pandoc.
- With `--email-obfuscation=javascript`, the HTML writer writes the identifier, the classes and the other attributes of an e-mail link as Pandoc does.
- A div with `wrapper="1"` gives its attributes to each inline element of a plain block and to each notes section inside it. The notes of such a div come after the div, as in Pandoc.
- With `--reference-location=block`, the HTML writer puts the notes inside a div with `wrapper="1"` at the same place as Pandoc. The block in such a div has the level of the div. So when such a div has the class `section`, the notes in its block quote, list, table, or figure come after each block of that container.
- A standalone HTML write whose template names `pagetitle` sets the page title when the document has no usable title, and logs `NoTitleElement`. The title is the base name of the first source file, else `Untitled`. This also applies to `pandoc.write` in Lua.
