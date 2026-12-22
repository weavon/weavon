### Fixed

- `weavon scan` reads the text of a PDF stream with a PNG predictor for each number of color components and for 1, 2, 4, 8 and 16 bits per component.
- `weavon scan` applies the predictor of a PDF stream to the filter that its parameters belong to, and also reads the short name `/DP` of the parameters.
- `weavon scan` reads a PDF file with the predictor and without it when viewers do not agree about the predictor.
