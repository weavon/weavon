### Fixed

- `weavon diff` keeps the images of both inputs in a DOCX or PDF redline. Before, it replaced each image with its description and warned "Could not fetch resource". An image that is only in the old document stays in the deleted text, and two images with the same name but different contents stay two images (#22).
- A text diff (`criticmarkup`, `html`, `markdown`, `json`) keeps the image paths of the inputs. Only an image whose path the old document uses for other bytes gets a name from its content hash. The same image bytes under two names are one image, not a change.
