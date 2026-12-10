### Fixed

- The DOCX reader counts the first row as a header row when `w:tblLook` turns on `firstRow`, also when other rows have `w:tblHeader`. In compat mode only the value `1` turns it on, as in <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->.
- The DOCX reader takes the alignment of a table cell from the first paragraph of the cell, and the column alignment from the first row when the table has no body row, as <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> does.
