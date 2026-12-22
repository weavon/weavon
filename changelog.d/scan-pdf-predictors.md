### Fixed

- `weavon scan` reads the text of a PDF stream with a PNG predictor for each number of color components and for 1, 2, 4, 8 and 16 bits per component.
- `weavon scan` applies the predictor of a PDF stream to the filter that its parameters belong to, and also reads the short name `/DP` of the parameters.
- `weavon scan` reads a PDF file with the predictor and without it when viewers do not agree about the predictor.
- `weavon scan` also reads the short name `/F` of the filters of a PDF stream.
- `weavon scan` reads a PDF object stream that needs an object of a different object stream, and reports an incomplete scan when it cannot read an object stream.
- `weavon scan` uses the cross-reference data of a PDF file to select the objects of an object stream, and reports an incomplete scan when the file has no such data and viewers do not agree about the copy of an object.
- `weavon scan` gives its two readings of a PDF file the same limits.
- `weavon scan` reads an object that the cross-reference data of a PDF file marks as free when a page still refers to the object.
