### Fixed

- The front matter of a chapter in `weavon build` can name a style sheet of the project only. A build of separate files also accepts the folders of the inputs and the resource path. A book also takes its images only from the project.
- A book reads a relative style sheet path in the front matter of a chapter from the project folder, also when the command runs in a different folder.
- The book PDF reads a `pdf-css` file of the project that the front matter of a chapter names, also when the file name has a brace.
- `weavon redact` names the charts, the SmartArt, the macros, the ActiveX controls, and the thumbnail that it omits from a DOCX file, in the warning and in `omitted_parts`. It finds each omitted part in each letter case of the part name.
- `weavon redact` counts the images that it cannot check, such as EMF, WMF, TIFF, and WebP, in a warning and in `unchecked_images`. The JSON report has the same text in `warning`. With `--verify`, such an image does not pass.
- `weavon redact --verify` checks the bytes of each image in a data URI, and the text and the images in an SVG image of a data URI.
- `weavon redact` keeps the page settings of the front matter in a PDF, for example `papersize` and `margin`, when the profile is `pii` or `secrets`.
