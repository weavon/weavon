### Fixed

- `--compat=pandoc` writes the EPUB package metadata in the order of Pandoc. It reads the accessibility keys, the collection, the subject refinements, the creator roles, and the ONIX identifier types as Pandoc does.
- `--compat=pandoc` writes the EPUB title from a list of titles, the notes of the title page, the `abstract-title`, the `dir` attribute, and the citation CSS as Pandoc does.
- The links of an EPUB with `--id-prefix` equal the links of Pandoc in `--compat=pandoc`. Images in the title of an EPUB go into the package before the title is written.
- `--compat=pandoc` gives a file in an EPUB the media type of Pandoc when the file is not an image, audio, or video. A cover image whose size Pandoc does not find gets the size of Pandoc.
