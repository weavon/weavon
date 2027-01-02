# Weavon for Python

This package converts, compares, chunks and checks documents in the Python process. It also gives a typed Pandoc AST for filters that you write in Python.

The package starts no subprocess and needs no Python package outside the standard library. It replaces `pypandoc` and JSON filters that run as separate processes.

It has two backends, and `weavon.backend()` gives the name of the active one.

- `native` is the extension module `weavon._native`. It has each function and each option of this page.
- `ctypes` loads the Weavon C library (`libweavon_c`). It is active when the extension module is not in the package. A call that needs the extension raises `CtypesUnsupportedOptionError`, and this page marks each of these functions and options as native only.

## Install

Install the prebuilt wheel from PyPI. The wheels for macOS, Linux and Windows have the native extension `weavon._native` and the C library `libweavon_c`, so you need no Rust toolchain and no `WEAVON_LIB_PATH`.

```sh
pip install weavon
```

The Linux wheels are `manylinux_2_28` wheels. They work on glibc 2.28 or newer, including Debian 10+, Ubuntu 20.04+, and RHEL 8+ / AlmaLinux 8+. On other Linux systems (such as Alpine/musl) or unsupported platforms, PyPI also provides a source distribution (`sdist`) that pairs with a locally built `libweavon_c` library as the next section shows.

### Build from source

With a Rust toolchain, one command builds the native extension and installs the package.

```sh
pip install ./bindings/python
```

The build makes the extension when `bindings/python/weavon/` has no C library. Set the environment variable `WEAVON_PYTHON_NATIVE` to `1` to make it in each case, or to `0` to leave it out. The variables of Cargo also apply, for example `CARGO_BUILD_TARGET` and `RUSTFLAGS`. On macOS, `MACOSX_DEPLOYMENT_TARGET` sets the oldest system version for the extension, and its default is 13.0.

To use the `ctypes` backend, build the C library with the `dist-lib` profile. This profile keeps `panic = "unwind"`, so an internal error becomes an exception.

```sh
cargo build -p weavon-c --profile dist-lib
export WEAVON_LIB_PATH="$PWD/target/dist-lib/libweavon_c.dylib"
WEAVON_PYTHON_NATIVE=0 pip install ./bindings/python
```

`WEAVON_LIB_PATH` names the library file or its directory. `WeavonClient` and `default_client` always use the C library.

The package looks for the library in this order.

1. The `lib_path` argument of `WeavonClient`.
2. The `WEAVON_LIB_PATH` environment variable.
3. The `weavon` package directory.
4. The search path of the system linker.

The library file is `libweavon_c.dylib` on macOS, `libweavon_c.so` on Linux and `weavon_c.dll` on Windows. If the package cannot find the library, it raises `WeavonLibraryNotFoundError`.

## Convert

```python
import weavon

html = weavon.convert("# Hello\n\nSome *text*.", "html", "markdown")

# Binary formats give bytes. The built-in engine makes PDF 1.7.
pdf = weavon.convert_bytes("# Report", "pdf", "markdown")

# Keep only the main article of a web page, and make the links absolute.
text = weavon.convert(page, "markdown", "html",
                      main_content=True, clean=True, base_url="https://example.com/")
```

With no input format, Weavon finds the format from the input. Pass `mode=CompatMode.PANDOC` (or `compat="pandoc"`) for <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> compatibility. Text formats match Pandoc output byte for byte where covered by the conformance suite, structured formats such as JSON match by parsed content regardless of key order, and packaged archive formats such as DOCX, ODT, PPTX, and EPUB match by archive contents rather than ZIP byte layout. See [docs/ISSUES.md](https://github.com/weavon/weavon/blob/main/docs/ISSUES.md) for known differences.

```python
import weavon
from weavon import CompatMode

weavon.convert("*x*", "html", "markdown", mode=CompatMode.PANDOC)
```

`CompatMode.PANDOC_3_15`, `CompatMode.PANDOC_3_14`, and `CompatMode.PANDOC_3_13` select the same mode.

`weavon.formats()` gives the names of the input formats and the output formats. `weavon.formats("pandoc")` gives the names that Pandoc also has.

### Options

`convert`, `convert_bytes`, `parse`, `render` and `render_bytes` take the same keyword options. `weavon.ConvertOptions` lists them with their types, so an editor completes them and a type checker finds a wrong name. Most names are the long option names of the `weavon` program with `_` in place of `-`. The options from `read_file` to `slide_level` in that list are native only, but the `ctypes` backend also has `reference_doc`.

```python
html = weavon.convert(
    text, "html", "markdown",
    standalone=True, toc=True, number_sections=True, highlight_style="kate",
    metadata={"title": "Report"},
    template="$title$\n$body$",
    citeproc=True, bibliography="refs.bib", files={"refs.bib": bibliography_bytes},
)
```

For PDF output, `convert_bytes`, `render_bytes`, `Document.to_pdf`, and `Document.to_format` raise `WeavonConvertError` if the fonts lack a character. The error lists Unicode code points. For a preview, use `convert_with_diagnostics` and check for `W_PDF_GLYPH_MISSING`. A question mark replaces each missing character in the preview.

PPTX input omits speaker notes and hidden slides by default. Use `from_format="pptx+x_notes+x_hidden"` to include both in a PDF.

`convert_with_diagnostics` also returns the warnings of a conversion that succeeds. Each entry of `diagnostics` has `code`, `severity`, `message`, `location`, `secondary`, `help` and `suggestion`. `location` has the lines and the columns, or it is `None` when the place is not known.

```python
result = weavon.convert_with_diagnostics("See @fig:none.", "html", "markdown+x_crossref")
result["output"]                        # '<p>See ...</p>'
result["diagnostics"][0]["code"]        # 'W_CROSSREF_UNRESOLVED'
```

Give a function as `progress` to follow a conversion. It gets a dict at the start of each stage, and `stage` is for example `read`, `include`, `crossref` or `write`. An exception in the function stops the conversion.

```python
weavon.convert(text, "html", "markdown", progress=lambda event: print(event["stage"]))
```

`convert_with_log` (native only) also returns the messages of the conversion. Its result has `output`, `log` with the entries of the Pandoc `--log` file, and `diagnostics`.

### Files and web resources

A conversion reads no file and opens no network connection. The caller gives each resource. These options are native only.

| Option | Use |
|---|---|
| `files` | The content of each text file by its path, for example a bibliography, a CSL style or a part of a template |
| `media` | The bytes of each image by its path |
| `read_file` | A function that gets a path and returns `bytes`, `str`, or `None` when there is no such file |
| `fetch` | A function that gets a URL and returns the bytes, or a tuple of the bytes and the MIME type |

```python
from pathlib import Path

folder = Path("report").resolve()

def read_file(name):
    path = (folder / name).resolve()
    return path.read_bytes() if path.is_relative_to(folder) and path.is_file() else None

docx = weavon.convert_bytes(text, "docx", "markdown", read_file=read_file)
```

The document chooses the path and the URL, so check both before you read the data. With `read_file`, a native-mode conversion also replaces each `!include FILE` line with that file. Set `enable_include=False` to keep the line. An include directive of reStructuredText, Org, AsciiDoc or Typst reads no file, also when you give a callback.

### Filters

`filters` is a list of steps between the reader and the writer (native only). A step has one of these forms.

- A function that gets a `weavon.Document`. It changes the document in place, or it returns a new one.
- `"citeproc"`, which makes the citations and the bibliography at this place in the list. `citeproc=True` does it after the last filter.
- `{"lua": source}`, the text of a Pandoc Lua filter. It reads files only through `files` and `read_file`, and it starts no program.
- `{"wasm": data}`, the bytes of a WebAssembly filter, as the `weavon` option `--filter FILE.wasm` takes it.

```python
from weavon import ast as A

def shout(doc):
    return A.walk(doc, inline=lambda node: A.Str(node.c.upper()) if node.t == "Str" else None)

weavon.convert("*hello*", "html", "markdown", filters=[shout, {"lua": lua_source}])
```

An exception of a filter or of another callback is the `__cause__` of the `WeavonConvertError` that the call raises.

### Time limits and cancellation

Give `timeout_ms` to stop a long conversion. A conversion that passes the time limit raises `WeavonTimeoutError`. The value 0, which is the default, means no time limit. The maximum supported value is `3_153_600_000_000` (100 years); larger values raise `WeavonInvalidArgError`.

```python
from weavon import WeavonTimeoutError

try:
    html = weavon.convert(big_text, "html", "markdown", timeout_ms=2000)
except WeavonTimeoutError:
    html = None
```

To cancel a conversion from another thread, pass a `weavon.CancelToken` as `cancel_token` and call its `cancel()` method. A cancelled conversion raises `WeavonCancelledError`. Both backends release the global interpreter lock (GIL) during a conversion.

Each function that reads or writes a document takes `cancel_token` and `timeout_ms`. A method of `Document` takes `cancel_token`. For `lint`, `timeout_ms` is native only.

With the native backend, a call returns a few milliseconds after the cancel or the time limit. The work ends in its own thread at the next checkpoint of the reader or the writer. With the `ctypes` backend, the call returns at that checkpoint, so it can run a short time after the limit.

## Compare

```python
weavon.diff("The old text.", "The new text.")              # CriticMarkup text
weavon.diff(old, new, "html", author="Ann")                 # HTML text
docx = weavon.diff(old, new, "docx", author="Ann")          # bytes with tracked changes
pdf = weavon.diff(old, new, "pdf")                          # bytes, changes in color
```

## Chunk for retrieval

```python
for chunk in weavon.chunk(text, "markdown", max_tokens=512, overlap_tokens=64):
    print(chunk["heading_path"], chunk["markdown"])
```

## Check

```python
findings = weavon.lint(text, "markdown")                    # a list of findings
sarif = weavon.lint(text, "markdown", format="sarif")       # a SARIF 2.1.0 log
report = weavon.lint(text, "markdown", format="human")      # text
```

## Edit

`edit` replaces one text in the source of a document and keeps each other byte (native only). The old text must occur one time, or you set `replace_all=True`.

```python
result = weavon.edit(text, "old words", "new words", from_format="markdown", address="b2")
result["output"]          # the changed source
result["receipt"]         # the address of each change, and the SHA-256 of the text before and after

redline = weavon.edit(docx, "30 days", "60 days", from_format="docx",
                      track_changes={"author": "Ann", "date": "2026-01-15T00:00:00Z"})
```

`expect_sha256` refuses an input that another program changed. For a DOCX document, `track_changes` makes the edit a tracked change of Word, and `output` is `bytes`.

## Addresses

`inspect`, `extract`, `check` and `edit` name a part of a document with an address, `SOURCE#PART`. The Rust library, the C ABI, the Node.js package and the WebAssembly module give the same addresses. `source_name` sets SOURCE, and its default is `-`.

| Format | Address | Example |
| --- | --- | --- |
| Markdown, DOCX, HTML, ODT and other text documents | `bN`, the top-level block N | `notes.md#b2` |
| The same formats, PDF and PPTX | `hNUMBER`, the section of a numbered heading or clause | `contract.docx#h4.2` |
| PDF and PPTX | `pN`, the page or slide N, and `pN/bM`, its block M | `report.pdf#p14/b3` |
| XLSX and ODS | `SHEET/CELL:CELL`, a cell range | `book.xlsx#Summary/A1:C4` |

Numbers count from 1. `inspect` gives an address to each block that has one, and `section` to each heading with a number that no other heading has. A block of a PDF document has no address when the pages do not hold its text as often as the document, for example a table that crosses two pages. `extract` also takes `pN` and any other cell range. The text of a cell range has one line for each row with text and a tab between two cells. An address that names no part, or more than one, is an error that names the correct form or the candidates.

```python
outline = weavon.inspect(text, "markdown", source_name="notes.md")
outline["parts"][1]       # {"kind": "Para", "address": "notes.md#b2"}
block = weavon.extract(text, "markdown", address="b2", source_name="notes.md")
block["text"]             # the source text of block 2
section = weavon.extract(contract, address="h4.2", source_name="contract.docx")
cells = weavon.extract(book, address="Summary/A1:C4", source_name="book.xlsx")
findings = weavon.check(text, "markdown", source_name="notes.md")["findings"]
```

Each result has `revision`, with the source, the SHA-256 of the input and the analysis id. `extract` gives at most `tokens` tokens of text, 4000 by default. `read` is another name of `extract`. With `envelope=True`, the text is in an untrusted-content envelope. The `block_start` of a chunk counts from 0, so `outline["parts"][block_start]` has the address of its first block.

## AI framework adapters

The adapters give Weavon documents to LangChain, LlamaIndex and code that uses MarkItDown. Each adapter works without its framework. When the framework is installed, the adapters give its `Document` class.

```python
from weavon.adapters.langchain import WeavonLoader
from weavon.adapters.llamaindex import WeavonReader
from weavon.adapters.markitdown import WeavonMarkItDown

docs = WeavonLoader("notes.md").load()                 # Document(page_content, metadata)
documents = WeavonReader().load_data("notes.md")       # Document(text, metadata, doc_id)
result = WeavonMarkItDown().convert("report.docx")     # text_content, title, diagnostics
```

The loader and the reader give one document for each chunk. With `mode="document"`, they give one document for the whole file. `max_tokens` and `overlap_tokens` set the chunks, 512 and 64 by default. `WeavonReader` also works as a `file_extractor` of `SimpleDirectoryReader`.

A path must name a regular file within the input limit of the library. For a different path, each adapter raises `WeavonInvalidArgError`.

The metadata of a chunk has these members.

| Member | Value |
|---|---|
| `source` | The path, or `-` for bytes. `source_name` changes it. |
| `address`, `addresses` | The address of the first block, and of each block of the chunk |
| `revision` | The source, the SHA-256 of the input and the analysis id |
| `heading_path` | The headings above the chunk |
| `chunk_index`, `block_start`, `block_end`, `token_estimate` | The position and the size of the chunk |
| `document_metadata` | The metadata of the document, for example `title` |
| `untrusted_envelope` | The `open` and `close` lines of the untrusted-content envelope of the document |

To give a chunk to a language model as untrusted data, put it between the two envelope lines. A document of the whole file has `outline` in place of `heading_path`. The metadata has no `page` field. For a PDF or PPTX file, each block address in `address` and `addresses` names its page, for example `report.pdf#p4/b7` for block 7 of page 4.

`WeavonMarkItDown` converts a path, bytes or a binary stream to GitHub Markdown. `convert_stream` takes the format from `stream_info` or `file_extension`. `diagnostics` holds the findings of `check`. The adapter reads local data only and does not fetch URLs.

## In-process filters

`weavon.parse` reads a document into a plain Python AST `Document` with `.blocks` and `.meta`. `weavon.walk` applies your callbacks to the nodes, and `weavon.render` writes the result. Use `weavon.Document.parse` instead when you want an in-memory managed document with `.to_format()`, `.to_pdf()`, `.blocks_len()`, `.meta()`, and selective `.walk(dict)`. All of these steps run in process.

```python
import weavon
from weavon import ast as A

doc = weavon.parse("# Hello\n\nVisit *world*.", "markdown")

def shift_headers(node):
    if node.t == "Header":
        node.level += 1
        return node
    return None

def strong_emphasis(node):
    if node.t == "Emph":
        return A.Strong(node.content)
    return None

doc = weavon.walk(doc, block=shift_headers, inline=strong_emphasis)
print(weavon.render(doc, "html"))
```

A callback returns one of these values.

- `None` keeps the node.
- A node replaces the node.
- A list of nodes puts the nodes in the place of the node. An empty list deletes the node.

The walk is bottom-up. A callback gets a node with filtered children. The walk reaches nodes in metadata, notes, table cells, captions, lists and quotes. The `meta` callback gets the metadata dict and can return a new dict. The walk does not change the input document.

Each node keeps the exact Pandoc JSON structure in `node.t` and `node.c`. A node type that the package does not know keeps its content, so `Document.from_json(raw).to_json()` gives the same JSON. Typed accessors give access to common fields, for example `node.text`, `node.content`, `node.attr`, `node.level` and `node.target`. The `weavon.ast` module has a constructor for each common node, for example `Str`, `Para`, `Header`, `Link`, `Div` and `Table`.

## Move from pypandoc

Change one import line, and your pypandoc calls run in process with no `pandoc` program.

```python
from weavon import compat as pypandoc

html = pypandoc.convert_text("# Hello", "html", format="md")
pypandoc.convert_file("report.md", "pdf", outputfile="report.pdf")
```

`convert_text`, `convert_file`, `get_pandoc_formats`, `get_pandoc_path`, and `get_pandoc_version` take the same arguments as in pypandoc, and the output matches <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->. A PDF comes from the built-in engine, so it needs no TeX.

`extra_args` takes the options of `weavon.compat.SUPPORTED_EXTRA_ARGS`, for example `--citeproc`, `--bibliography=FILE`, `--template=FILE`, `--reference-doc=FILE`, `--lua-filter=FILE`, `--resource-path=FOLDERS`, `-M KEY=VALUE`, `-V KEY=VALUE`, `--wrap=none` and `--number-sections`. `filters` takes Lua files with the extension `.lua` and Python functions. The `ctypes` backend has `--standalone`, `--toc`, the math options, `--reference-doc=FILE` and `--pdf-engine=embedded`.

Any other option raises `weavon.compat.CompatError`, which is a `RuntimeError` like the errors of pypandoc. A filter program, for example `pandoc-crossref`, also raises `CompatError`, because the package starts no process.

`convert_file` reads the images and the included files that the document names. It searches the folder of the input file and the folders of `--resource-path`. It does not follow a symbolic link or a path that leaves these folders. The `ctypes` backend reads only the images of DOCX, PDF and other packaged outputs.

`--template=FILE` reads this file and the partials that it names, from the folder of the template. The document gets no other file of that folder.

## Errors

Each error is a `WeavonError` with a `status` attribute.

| Class | Status | Cause |
|---|---|---|
| `WeavonInvalidArgError` | 1 | An argument is not valid. A string argument with a NUL character is an example. |
| `WeavonConvertError` | 2 | The conversion failed. An unknown format is an example. |
| `WeavonPanicError` | 3 | Weavon stopped on an internal error. |
| `WeavonUtf8Error` | 4 | A text input or a string argument is not valid UTF-8. |
| `WeavonCancelledError` | 5 | The `cancel_token` was cancelled. |
| `WeavonTimeoutError` | 6 | The conversion passed its `timeout_ms` limit. |

`WeavonCancelledError` and `WeavonTimeoutError` are subclasses of `WeavonConvertError`, so code that catches `WeavonConvertError` also catches them. Both backends raise the same classes. `CtypesUnsupportedOptionError` is also a `NotImplementedError`.

## Run the tests

```sh
WEAVON_LIB_PATH=/path/to/libweavon_c.dylib python3 -m unittest discover -s bindings/python/tests -v
```

## License

MIT OR Apache-2.0
