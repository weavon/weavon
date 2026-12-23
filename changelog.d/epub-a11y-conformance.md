### Fixed

- The EPUB writers of native mode give books that EPUBCheck 5.4.0 accepts for raw HTML, attributes, identifiers, languages, and metadata that EPUB does not permit.
- A native EPUB 2 book shows math as SVG, because EPUB 2 has no MathML. It writes the numbers of a list that does not start at 1, the state of a task list, and the other elements of HTML5 with elements of XHTML 1.1.
- A native EPUB has no link to a page or an identifier that the book does not have, and Weavon reports each such link. A raw HTML link to a heading in another chapter goes to that chapter.
- A native EPUB shows the description of an image that Weavon cannot find. The navigation page shows the images of the headings.
- The stylesheet of a native EPUB brings the files of `url()` and `@import` into the book.
- A native EPUB has a fallback for each image type that a reading system can refuse, such as BMP and TIFF.
- The notes of a native EPUB title go after the title page. Each chapter page has the title of its first heading.
