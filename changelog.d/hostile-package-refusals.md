### Fixed

- Say why a DOCX, PPTX, XLSX, ODT or EPUB file is refused when it is cut off, protected by a password, or uses an external XML entity, and say what to do (#22). Compat mode keeps the <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> messages, and a cut-off file now gets the same message as in <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->.
- Refuse an FB2, JATS, DocBook, OPML, EndNote XML or Pandoc XML file that uses an external XML entity, and say why. A `--reference-doc` file gets the same named refusals as an input file.
- A Word, Excel or PowerPoint 97-2003 file with an encrypted object inside it gets the refusal for a legacy binary Office file. Only the two encryption streams of the root storage make a file password-protected.
- Refuse an EPUB chapter that uses an external XML entity, as for each other XML part of the file.
