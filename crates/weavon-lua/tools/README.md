# Lua replay tools

Each tool in the table writes a file in `tests/replay/` from the cases in
the tool. The header of a case file names the tool that wrote it. The test
`tests/replay.rs` replays each case file with its `*-expected.txt` file.

| Tool | File it writes |
| --- | --- |
| `image-matrix.py` | `image.txt`, the image metadata cases |
| `layout-matrix.py` | `layout.txt`, the layout and template cases |
| `log-matrix.py` | `log.txt`, the logging cases |
| `mediabag-matrix.py` | `mediabag.txt`, the media bag cases |
| `run-filter-matrix.py` | `run-filter.txt`, the nested filter and reference cases |
| `simple-table-matrix.py` | `simple-table.txt`, the `SimpleTable` cases |
| `structure-matrix.py` | `structure-expected.txt`, the oracle result of each case in `structure.txt` |
| `zip-matrix.py` | `zip.txt`, the ZIP archive cases |

Edit `cases.txt` and `quarto.txt` by hand. `quarto.txt` has the cases of the Lua
API that the filters of Quarto use. Then run `record-replay.py cases` or
`record-replay.py quarto` to record the oracle results.
