### Fixed

- `weavon redact` removes each part of a JPEG, GIF or PNG image that does not set how the image looks, and `--verify` reports each such part. The removal now includes JPEG thumbnails and color profiles, GIF application and plain text extensions, and unknown PNG chunks. An animated GIF keeps its loop count. An image with a wide-gamut color profile can show slightly different colors.
- `weavon redact` keeps the Adobe header of a JPEG image, so the colors of a CMYK image stay correct.
