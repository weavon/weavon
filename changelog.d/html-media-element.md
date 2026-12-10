### Fixed

- The HTML and EPUB writers pick `img`, `video`, `audio` or `embed` for an image from the type of its file extension, as <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> does. For example, `a.pdf` and `a.so` give `embed`, and `a.yaml` and `a.heic` give `img`.
- The EPUB writer gives an image with no description an empty `alt` attribute.
- In compat mode, the EPUB and ODT writers name each media file from the type of its source extension, for example `file0.so` for an image named `image.bin`.
