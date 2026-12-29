# Weavon in the browser

## Edit privately

The private editor opens plain text, Markdown, DOCX, PPTX and XLSX files
up to 16 MiB. Build it from the repository root with Rust and Python 3.11
or later.

```sh
rustup target add wasm32-unknown-unknown
cargo build --locked --manifest-path companions/Cargo.toml --release -p weavon-browser --target wasm32-unknown-unknown
target=${CARGO_TARGET_DIR:-companions/target}
python3 -B web/stage.py "$target/wasm32-unknown-unknown/release/weavon-browser.wasm" "$target/web"
python3 -B web/serve.py "$target/web"
```

Open [the editor](http://127.0.0.1:3030/). Wait for **Ready offline**
before disconnecting. The browser caches the editor files. It never adds
your document to the cache. **Save a copy** downloads the current bytes.
Closing or replacing a document discards unsaved changes.

1. Choose **Open file**, drop a file, or try the sample.
2. Pick a passage or cell. The arrow keys move between selections. Press
   Enter to focus the separate edit field. Previous and Next change pages.
3. Change the value and choose **Apply** or press Ctrl+Enter or Command+Enter.
   Focus returns to the preview. For a spreadsheet, choose the cell type.
   The editor shows changes to formula results. If it cannot calculate them,
   the edit fails and the previous file stays open.

The preview draws each selection on a canvas. A button at the same position
gives its address, text and selection state to the keyboard and screen reader.
Edit the full text in the field even when the preview shortens a long line.

## Serve the editor

Serve the staged directory on HTTPS or loopback. The supplied Python server
sends the policy in `_headers` on every staged path, including the private page,
the dedicated worker, the toolkit page `server.html` and the service worker
`offline.js`. Apply those response headers on your host as well. The private
page and document worker require `worker-src 'self'`,
`script-src 'self' 'wasm-unsafe-eval'` and `connect-src 'none'`. `server.html`
uses the toolkit same-origin policy, and `offline.js` allows only same-origin
scripts and fetches. The service worker loads the fixed list of application
assets during installation. The document worker reads the module from a
same-origin script and runs one document at a time. It never calls the
server API. Opening another file or closing the page terminates that worker.

The staging command prints the gzip level 9 sizes of the module script
(including its loader), the remaining assets and the font. It counts every
file once and fails if a category or the overall package exceeds its limit.
The distribution includes the [Instrument Sans licence](../third_party/licences/instrument-sans-ofl.txt).

## Use the server toolkit

Run `weavon serve --ui web` from the repository root and open
[the toolkit](http://127.0.0.1:3030/). The **Server** engine sends documents
to the same origin through the [native API](../docs/SERVER.md). Serve only
a trusted public directory. The staged toolkit is a separate page,
`server.html`. Its Server option needs a host that provides the native routes.

Use **Convert** to change the format, **Compare** for a redline, **Check**
for diagnostics, **Format** for Markdown or **Inspect** for chunks and the
document tree. Clear **Live** to pause updates. Press Ctrl+Enter or
Command+Enter to run the selected tool.

## Use the editor protocol

Give `weavon_wasm_add_part` one binary part named `input`. Call
`weavon_wasm_edit` with a JSON request. Callers that omit `protocol` keep
the original JSON response. The following request reads up to 32 selections
at a zero-based offset.

```json
{"protocol":"editor.v1","source":"notes.md","from":"markdown","action":"open","offset":0}
```

The format is `plain`, `markdown`, `gfm`, `docx`, `pptx` or `xlsx`. A successful
`WasmResult.data` has a 4-byte unsigned header length and an 8-byte unsigned
body length, both little-endian. Exactly 1 to 4,096 bytes of UTF-8 JSON follow,
then exactly the declared body bytes. The whole frame must fit in 32 MiB.
Errors keep the usual nonzero code and JSON payload.

- **Open** returns `protocol`, `revision` and `total` in the header. The body
  contains a JSON array of `address`, `text`, `kind` and optional `display` values.
- **Apply** uses the same source, format and binary part. Set `action` to
  `apply`, supply the selected `address`, the previous `revision` as
  `expect_sha256`, and the replacement string as `new`. For a cell, supply
  `kind` as `text`, `number`, `boolean`, `empty` or `formula`. The header contains
  `protocol`, `receipt` (including `moves`) and `formula_deltas`, bounded to
  the header limit. When an edit produces more changes, moves or formula deltas
  than fit in the header, the header includes `changes_omitted`, `moves_omitted`
  or `formula_deltas_omitted` with the omitted counts while keeping every change
  and recalculated value in the raw body. The raw body is the complete edited
  file. Use it as the next input. A changed revision or an address from a
  different file fails before writing.

## Verify

Run the following commands after building and staging. Set `WEAVON_BIN`
to test a particular CLI. For the browser test, install Playwright and
axe-core for Node and install the Chromium, Firefox and WebKit engines.

```sh
WEAVON_WASM_PATH="$target/wasm32-unknown-unknown/release/weavon-browser.wasm" python3 -B web/test_web.py
node web/test_bridge.cjs
node web/test_worker.cjs "$target/web"
node web/test_browser.cjs "$target/web"
node --expose-gc --max-old-space-size=256 web/test_memory.cjs "$target/web"
```

The browser test reloads offline and checks the canvas, focus, downloaded
bytes, reopened selections, accessibility and network activity. It reports
minimum, median and maximum milliseconds from file selection or form submission
through the task after the next animation frame. It checks that the canvas
drew the expected text and the matching button received focus. The 16 MiB
case separately checks every saved byte and reports WASM pages. The Node
probe samples V8 heap and external memory across five operations.
