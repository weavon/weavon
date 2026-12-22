### Added

- `weavon_epub::accessibility::check` checks an EPUB book against EPUB Accessibility 1.1. It finds problems in the metadata, the navigation, the languages, the image descriptions, the headings, the tables, and the links. Each finding has a stable rule identifier such as `epub-a11y-image-alt`, a severity, the path of the file, the requirement, and the correction.
- `accessibilityConformsTo` and `accessibilityCertifiedBy` in the document metadata write the conformance claim of a native EPUB and the name of the evaluator.

### Changed

- The accessibility metadata of a native EPUB describes the content of the book. The package claims `alternativeText` only when each image has a description, and it has an `accessibilitySummary`. A native EPUB 2 book has the same metadata.
- The landmarks of a native EPUB have a link to the start of the content.
