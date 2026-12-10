### Fixed

- The EPUB writer puts an image of the title into the package.
- The EPUB writer moves each image, each webtex formula and each raw HTML `img`, `video`, `audio` and `source` file into the package before it writes the chapters. The media files take numbers in the order that <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> uses. An image in a note takes its number at the note reference.
- In EPUB, a webtex formula becomes an image in a `math` span, as in <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->.
- In compat mode, a local file with no known type keeps the extension of its source, for example `file6.yaml`, or gets no extension.
- In compat mode, an EPUB chapter with a script has no `scripted` property, as in <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->. A native EPUB keeps the property, because EPUB 3 requires it.
