### Fixed

- In native mode, the DOCX writer finds the type of an image from its bytes. A PNG, JPEG, WMF or EMF image named `image1.bin` or with a wrong extension stays in the document, and a WMF or EMF image gets the size of its header.
- In compat mode, the DOCX reader and writer give an image the type of its file extension, as <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> does. An image named `image1.bin` or with no extension becomes an `application/octet-stream` part with the extension `.so`, and a file such as `.pdf` or `.txt` keeps its own type.
- The DOCX writer writes the media parts and their content types in the order of their source paths, as <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> does.
