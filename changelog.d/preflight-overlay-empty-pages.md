### Fixed

- `weavon check --preflight --overlay out.jpg` stops with exit code 6. Before, it made a folder named `out.jpg`. `--overlay` takes a folder or a `.png` file.
- `weavon check --preflight` stops with exit code 43 and names the cause for a PDF with no pages, and for a page with an empty MediaBox when it draws page images. Before, it exited 0 with no output or said that the page exceeded the size limit.
