### Fixed

- The HTML writer gives a section number to a heading at any depth. A section number that is longer than the output limit stops the write with an error.
- The HTML writer can break a line at one space inside an attribute name, as Pandoc does.
- The HTML writer reports the warnings of the heading text before the warnings of the heading attributes.
- The text of a code block without attributes no longer counts when the HTML writer decides a line break in the start tag of a table cell. The output is the same as the output of Pandoc.
- With `--email-obfuscation=javascript`, the HTML writer writes the identifier, the classes and the other attributes of an e-mail link as Pandoc does.
- A div with `wrapper="1"` gives its attributes to each inline element of a plain block and to each notes section inside it. The notes of such a div come after the div, as in Pandoc.
- A standalone HTML write whose template names `pagetitle` sets the page title when the document has no usable title, and logs `NoTitleElement`. The title is the base name of the first source file, else `Untitled`. This also applies to `pandoc.write` in Lua.
