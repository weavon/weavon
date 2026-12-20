### Fixed

- The front matter of a chapter in `weavon build` can name a style sheet of the project only. A build of separate files also accepts the folders of the inputs and the resource path. A book also takes its images only from the project.
- The book PDF reads a `pdf-css` file of the project that the front matter of a chapter names, also when the file name has a brace.
- `weavon redact` names the charts, the SmartArt, and the macros that it omits from a DOCX file, in the warning and in `omitted_parts`.
- `weavon redact` counts the images that it cannot check, such as EMF, WMF, TIFF, and WebP, in a warning and in `unchecked_images`. With `--verify`, such an image does not pass.
