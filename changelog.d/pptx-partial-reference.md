### Fixed

- A PPTX `--reference-doc` with no presentation part is joined with the default deck, as in <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->. Each part of the reference replaces the default part with the same path, and each layout gets the warning that Pandoc gives.
- The warnings for the layouts that a PPTX reference lacks come in the order of <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->.
- A PPTX reference whose relationships name a missing part, such as `docProps/custom.xml`, converts. Before, the conversion stopped with an error.
- A PPTX reference keeps only the extra entries that Pandoc keeps: themes, layouts, `ppt/media/image*` files and fonts. Each kept entry gets the content type that Pandoc gives it, and images get one type for each extension.
