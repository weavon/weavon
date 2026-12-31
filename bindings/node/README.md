# Weavon for Node.js

This package converts, compares, chunks and checks documents in the JavaScript process. It also runs Pandoc AST filters that you write in JavaScript.

The published npm package has the Weavon WebAssembly module (`weavon_wasm.wasm`) with all formats. It starts no subprocess and has no npm dependency. It replaces `node-pandoc` and JSON filters that run as separate processes. It needs Node.js 22 or later. `createWeavon` also runs in browsers, Deno and Bun.

## Supported formats

The package reads <!-- fact:native_inputs -->67<!-- /fact --> formats and writes <!-- fact:native_outputs -->86<!-- /fact --> formats, for example Markdown, HTML, Pandoc JSON, DOCX, LaTeX, EPUB, PPTX, ODT, RST, Org and Typst. The built-in engine writes PDF 1.7 and needs no TeX. The outputs of `diff` are `criticmarkup`, `html`, `markdown`, `docx`, `json` and `pdf`.

`formats()` returns the format names that `from` and `to` accept in the loaded module. A module that you build from the repository with fewer Cargo features has fewer formats, and a page loads it faster.

The Node-API addon and the WebAssembly module take the same options and give the same results. `backend()` returns `"native"` or `"wasm"`.

## Install and load

Install the package from npm. The published package includes `weavon_wasm.wasm`.

```sh
npm install weavon
```

Load it in Node.js with no arguments. `loadWeavon()` loads the packaged `weavon_wasm.wasm` automatically, or uses the native Node-API addon when present. Pass a path or a `file` URL, or set `WEAVON_WASM_PATH`, if you want to load a custom WebAssembly build.

```js
import { loadWeavon } from "weavon";

const weavon = await loadWeavon();
```

In a browser, pass the `.wasm` bytes or a `Response` to `createWeavon`.

```js
import { createWeavon } from "weavon";

const weavon = await createWeavon(fetch("/weavon_wasm.wasm"));
```

## Convert

```js
const html = weavon.convert({ input: "# Hello\n\n$x^2$", from: "markdown", to: "html", math: "svg" });
const pdf = weavon.convertBytes({ input: "# Report", to: "pdf" });
weavon.sniffFormat(bytes); // "html", "pdf", or null for plain text and Markdown
```

`sniffFormat` returns `null` when no file signature matches, including plain text and Markdown, and `convert` defaults to `markdown` in that case. Pass `compat: "pandoc"` or `compat: "pandoc-<!-- fact:pandoc_version_num -->3.15<!-- /fact -->"` for <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> compatibility. Text formats match Pandoc output byte for byte where covered by the conformance suite, structured formats such as JSON match by parsed content regardless of key order, and packaged archive formats such as DOCX, ODT, PPTX, and EPUB match by archive contents rather than ZIP byte layout. See [docs/ISSUES.md](https://github.com/weavon/weavon/blob/main/docs/ISSUES.md) for known differences. `"pandoc-3.13"` stays as an alias of `"pandoc-<!-- fact:pandoc_version_num -->3.15<!-- /fact -->"`, so older code keeps working.

For PDF output, `convert`, `convertBytes`, `Document.toPdf`, and `Document.toFormat` throw `WeavonError` if the fonts lack a character. The error lists Unicode code points. For a preview, use `convertWithLog` or `convertBytesWithLog` and check for `W_PDF_GLYPH_MISSING`. A question mark replaces each missing character in the preview.

PPTX input omits speaker notes and hidden slides by default. Use `from: "pptx+x_notes+x_hidden"` to include both in a PDF.

`convertWithLog` returns `{ output, log, diagnostics }`. `log` has the warnings in the JSON format of Pandoc.

## Files, filters and citations

A conversion reads no file and no URL until you give it one. Pass the files in `files`, or pass the callbacks `readFile` and `fetch`.

```js
import { readFile } from "node:fs/promises";
import { convertAsync } from "weavon";

const docx = await convertAsync(markdown, {
  from: "markdown",
  to: "docx",
  referenceDoc: await readFile("styles.docx"),
  files: { "refs.bib": await readFile("refs.bib") },
  bibliography: "refs.bib",
  citeproc: true,
  readFile: (path) => readFile(new URL(path, import.meta.url)),
  fetch: (url) => fetch(url),
});
```

| Option | Value |
| --- | --- |
| `files` | An object that maps a path to text or bytes. |
| `readFile` | A function that gets a path and `{ maxBytes }`. It returns text or bytes, or `null` for a missing file. |
| `fetch` | A function that gets an `http` or `https` URL and `{ maxBytes }`. It returns text, bytes, `{ body, contentType }` or a `Response`. |
| `filters` | A list of filters that run in order. |
| `progress` | A function that gets an event at the start of each stage. |

`readFile` and `fetch` get each path and URL that the document names. For a document from another person, permit only the paths and the hosts that you expect. An include directive of reStructuredText, Org, AsciiDoc or Typst reads no file, also when you give a callback.

Each entry of `filters` is one of these values.

- A function gets the Pandoc JSON document. It changes the document, or it returns a new one.
- `"citeproc"` runs the citations at that position.
- `{ wasm: bytes }` runs a WebAssembly filter.
- `{ lua: source }` runs a Lua filter. Only the Node-API addon has Lua.

The callbacks of an async function can return a promise. The callbacks of a sync function cannot. The WebAssembly module cannot wait for a promise, so it repeats the conversion when a promise has its value. An async filter can therefore run more than one time on the same document.

## Limits

WebAssembly allows 16 MiB by default for the document and all its files together (`MAX_INPUT_BYTES`), and 32 MiB by default for the output. Set `maxInputBytes` or `maxOutputBytes` on a conversion to allow up to 64 MiB. The next call uses the defaults again.

```js
const docx = convert(markdown, {
  from: "markdown",
  to: "docx",
  media: { "diagram.png": imageBytes },
  maxInputBytes: 64 * 1024 * 1024,
  maxOutputBytes: 64 * 1024 * 1024,
});
```

Weavon counts UTF-8 bytes for text and decoded bytes for base64. The JSON request limit is 32 MiB (`MAX_REQUEST_BYTES`) or twice `maxInputBytes`, whichever is larger. It includes base64 text, escaping, and JSON syntax. Pass files as `Uint8Array` to avoid base64 overhead.

`transform` checks the source and its files before it runs your filter. The generated JSON can be larger than the source, so the render step uses the larger of `maxInputBytes` and the default limit.

For larger inputs, WebAssembly allows up to four times the input limit for uncompressed archive contents, including the XML inside DOCX files. For `convertWithLog` and `convertBytesWithLog`, the JSON response limit scales with `maxOutputBytes` to leave room for base64 encoding and log entries.

WebAssembly limits nesting to 512 levels. The module has no file or network access unless you supply callbacks. The Node-API addon keeps the limits of the C ABI unless you set a smaller input or output limit.

## Compare, chunk and check

```js
weavon.diff({ old: "The old text.", new: "The new text." });     // CriticMarkup text
weavon.diff({ old, new: changed, to: "pdf" });                    // Uint8Array
weavon.chunk({ input: text, maxTokens: 512 });                    // chunks with heading_path
weavon.lint({ input: text, format: "sarif" });                    // a SARIF 2.1.0 log
```

## Edit

`edit` replaces a text and keeps each other byte of the document. The text must occur one time, or you set `replaceAll`. The receipt has the address and the SHA-256 before and after the edit.

```js
import { edit } from "weavon";

const { output, receipt } = edit(markdown, { from: "markdown", source: "notes.md", old: "30 days", new: "45 days" });
```

`address` limits the edit to one block, and `expectSha256` refuses an input that has other bytes. `trackChanges: { author, date }` writes the edit of a DOCX file as a tracked change.

## Addresses

`inspect`, `extract` and `check` name a part of a document with an address, `SOURCE#PART`. The Rust library, the C ABI, the Python package and the WebAssembly module give the same addresses. `source` sets SOURCE, and its default is `-`.

| Format | Address | Example |
| --- | --- | --- |
| Markdown, DOCX, HTML, ODT and other text documents | `bN`, the top-level block N | `notes.md#b2` |
| The same formats, PDF and PPTX | `hNUMBER`, the section of a numbered heading or clause | `contract.docx#h4.2` |
| PDF and PPTX | `pN`, the page or slide N, and `pN/bM`, its block M | `report.pdf#p14/b3` |
| XLSX and ODS | `SHEET/CELL:CELL`, a cell range | `book.xlsx#Summary/A1:C4` |

Numbers count from 1. `inspect` gives an address to each block that has one, and `section` to each heading with a number that no other heading has. A block of a PDF document has no address when the pages do not hold its text as often as the document, for example a table that crosses two pages. `extract` also takes `pN` and any other cell range. The text of a cell range has one line for each row with text and a tab between two cells. An address that names no part, or more than one, is an error that names the correct form or the candidates. In a WebAssembly module that you build, DOCX, PPTX, XLSX and ODS need the Cargo feature `office`. The packaged module has this feature.

```js
import { check, extract, inspect } from "weavon";

const outline = inspect(text, { from: "markdown", source: "notes.md" });
outline.parts[1];   // { kind: "Para", address: "notes.md#b2" }
const block = extract(text, { from: "markdown", source: "notes.md", address: "b2" });
block.text;         // the source text of block 2
const section = extract(text, { from: "markdown", source: "notes.md", address: "h4.2" });
const page = extract(pdf, { source: "report.pdf", address: "p14" });
const { findings } = check(text, { from: "markdown", source: "notes.md" });
```

Each result has `revision`, with the source, the SHA-256 of the input and the analysis id. `extract` gives at most `tokens` tokens of text, 4000 by default. With `envelope: true`, the text is in an untrusted-content envelope. The `block_start` of a chunk counts from 0, so `outline.parts[block_start]` has the address of its first block. A `WeavonClient` has the same three methods.

## AI framework adapters

The adapters give Weavon documents to LangChain, LlamaIndex and the Vercel AI SDK. They import no framework package.

```js
import { WeavonLoader } from "weavon/langchain";
import { WeavonReader } from "weavon/llamaindex";
import { weavonDocument, weavonTool } from "weavon/vercel";

const docs = await new WeavonLoader("notes.md").load();          // [{ pageContent, metadata }]
const documents = await new WeavonReader().loadData("notes.md"); // [{ text, metadata, id_ }]
const { text, chunks, metadata, addresses, untrustedEnvelope } = await weavonDocument(markdown, { source: "notes.md" });
```

The loader and the reader read a path, a `file` URL, a Blob or bytes. A path or a `file` URL must name a regular file of at most `MAX_INPUT_BYTES` bytes. They give one document for each chunk. With `mode: "document"`, they give one document for the whole file. `maxTokens` and `overlapTokens` set the chunks, 512 and 64 by default. `cancelToken` or `signal` stops them. The metadata has the same members as in the Python package: `source`, `address`, `addresses`, `revision`, `heading_path`, `chunk_index`, `block_start`, `block_end`, `token_estimate`, `document_metadata` and `untrusted_envelope`, the `open` and `close` lines of the untrusted-content envelope. The address of a PDF or PPTX block holds its page number.

`weavonDocument` reads text or bytes. `untrustedEnvelope` is the whole document in the envelope. `weavonTool` gives a tool that reads a document, or one block of it, in the envelope. Its description lists the block addresses and the addresses of the headings. It has no text of the documents and no sheet names, because that text is untrusted.

```js
import { generateText, jsonSchema, tool } from "ai";

const read = tool(weavonTool({ documents: { "notes.md": markdown }, schema: jsonSchema }));
await generateText({ model, tools: { read }, prompt: "Summarize the Method section of notes.md." });
```

## In-process filters

`parse` reads a document into the Pandoc JSON AST. `walk` applies your visitors to the nodes. `render` writes the result. All three steps run in process.

```js
import { loadWeavon, walk, header, strong, stringify } from "weavon";

const weavon = await loadWeavon();
const doc = weavon.parse("# Hello\n\nVisit *world*.", { from: "markdown" });

const filtered = walk(doc, {
  block(node) {
    if (node.t === "Header") return header(node.c[0] + 1, node.c[2], node.c[1]);
  },
  inline(node) {
    if (node.t === "Emph") return strong(node.c);
  },
});

weavon.render(filtered, { to: "html" });
weavon.render(filtered, { to: "markdown" });
stringify(filtered); // "Hello\nVisit world."
```

`transform` does the three steps in one call. `filter` is one visitors object or an array of visitors objects that run in order.

```js
const shiftHeaders = { block: (node) => (node.t === "Header" ? header(node.c[0] + 1, node.c[2], node.c[1]) : undefined) };
const removeNotes = { inline: (node) => (node.t === "Note" ? [] : undefined) };

weavon.transform("# Hello", { from: "markdown", to: "html", filter: [shiftHeaders, removeNotes] });
```

A visitor returns one of these values.

- `undefined` keeps the node.
- A node replaces the node.
- An array of nodes puts the nodes in the place of the node. An empty array deletes the node.

The walk is bottom-up. A visitor gets a node with filtered children. The walk reaches nodes in metadata, notes, citations, table cells, captions, figures, lists and quotes. The `meta` visitor gets the metadata object and can return a new object. The walk works on a copy, so it does not change the input document.

The package has a builder for each common node, for example `str`, `emph`, `link`, `para`, `header`, `codeBlock`, `div`, `bulletList` and `table`. `index.d.ts` gives the TypeScript types of the full AST.

The `weavon/ast` export gives the AST types, the builders, `walk`, and `stringify` without the conversion API. Use it in code that only builds or changes documents.

```js
import { walk, para, str } from "weavon/ast";
```

## Cancellation

Pass a `CancelToken` as `cancelToken` to `convert`, `convertAsync`, `WeavonClient.convert`, or the other conversion methods. When a token is already cancelled, both backends throw a `WeavonError` with `ResultCode.CANCELLED`.

```js
import { CancelToken, ResultCode, WeavonError, loadWeavon } from "weavon";

const weavon = await loadWeavon();
const token = new CancelToken();
token.cancel();

try {
  weavon.convert({ input: "# Draft", from: "markdown", to: "html", cancelToken: token });
} catch (error) {
  if (error instanceof WeavonError && error.code === ResultCode.CANCELLED) {
    // handle cancellation
  }
}
```

Each operation also has an async function, for example `convertAsync`, `chunkAsync`, `diffAsync` and `editAsync`. An async function stops while it runs. Give a `CancelToken` as `cancelToken` or an `AbortSignal` as `signal`. The promise rejects with `ResultCode.CANCELLED` and does not wait for the conversion to end.

```js
import { chunkAsync } from "weavon";

const controller = new AbortController();
const pending = chunkAsync(text, { from: "markdown", signal: controller.signal });
controller.abort(); // pending rejects with ResultCode.CANCELLED
```

The Node-API addon runs an async call in its own thread. In Node.js, the WebAssembly module runs in a `worker_threads` worker when the call has `cancelToken`, `signal` or `timeoutMs`. A cancel ends that worker. An async call with none of these options runs on the calling thread.

In a browser, `createWeavon` runs on the calling thread, and a cancel takes effect at the next check of the module. `createWeavonWorker` runs each call in a Web Worker, so a cancel does not wait for the module.

```js
import { createWeavonWorker } from "weavon";

const weavon = await createWeavonWorker(fetch("/weavon_wasm.wasm"));
const html = await weavon.convertAsync({ input: text, from: "markdown", to: "html", signal });
```

When the content security policy of the page refuses a `blob:` worker, give the option `spawn`. It returns a module worker whose script calls `serveWorker(self)`.

A page can start with a small module and load the complete module only when a call needs it. `createWeavonOnDemand` compares the formats of each call with the formats of the small module. A call that needs a different format, or citations, loads the complete module one time.

```js
import { createWeavonOnDemand, createWeavonWorker } from "weavon";

const weavon = await createWeavonOnDemand(
  await createWeavonWorker(fetch("/weavon-core.wasm")),
  () => createWeavonWorker(fetch("/weavon-all.wasm")),
);
const html = await weavon.convertAsync({ input: docxBytes, from: "docx", to: "html" });
```

Build the two modules from the repository. The feature list in `crates/weavon-wasm/src/lib.rs` tells which formats each module has.

```sh
cargo build -p weavon-wasm --target wasm32-unknown-unknown --profile dist
cargo build -p weavon-wasm --target wasm32-unknown-unknown --profile dist --features all-formats
```

## Timeouts

Give `timeoutMs` to an async function to set its time limit in milliseconds. The value is a whole number from 1 to 2147483647. When the call passes the limit, the promise rejects with `ResultCode.TIMEOUT`. An `AbortSignal` from `AbortSignal.timeout()` gives the same code. A value that is not a whole number in that range throws `ResultCode.INVALID_ARG`.

```js
import { convertAsync } from "weavon";

const html = await convertAsync(text, { from: "markdown", to: "html", timeoutMs: 5000 });
```

The sync functions, for example `convert` and `chunk`, refuse `timeoutMs`. Use the async function of the same name. The methods of a `WeavonClient` follow the same rule.

## Vite and Rollup

The `weavon/vite` plugin turns each imported Markdown or HTML file into an ES module. The module exports `html`, `meta` with the front matter as plain JSON, and `source` with the text of the file.

```js
// vite.config.js
import { weavonPlugin } from "weavon/vite";

export default { plugins: [weavonPlugin()] };
```

```js
import { html, meta } from "./posts/first.md";
```

The plugin loads the packaged `weavon_wasm.wasm` automatically, or uses `WEAVON_WASM_PATH` or the `wasm` option when set. The `formats` option maps other extensions to input formats, for example `{ ".txt": "markdown" }`. The `render` option holds writer options for the HTML, for example `{ math: "svg" }`. An HTML page that is an entry point of the build stays a page, and an import with a Vite query such as `?raw` stays as Vite makes it. The same plugin object works in Rollup.

## Errors

Each method throws a `WeavonError` on failure. The `code` property holds one of the `ResultCode` values.

| Code | Value | Cause |
|---|---|---|
| `INVALID_ARG` | 1 | An argument is not valid. |
| `CONVERT` | 2 | The conversion failed. An unknown format is an example. |
| `PANIC` | 3 | Weavon stopped on an internal error. |
| `UTF8` | 4 | A text input is not valid UTF-8. |
| `CANCELLED` | 5 | The call was cancelled through its `CancelToken` or `AbortSignal`. |
| `TIMEOUT` | 6 | The call passed its `timeoutMs` limit. |

After an internal error, the next call loads the WebAssembly module again, so you keep the same client. An error in a callback is the `cause` of the `WeavonError`.

## Run the tests

From a source checkout, build the WebAssembly module and run the test suite.

```sh
cargo build -p weavon-wasm --target wasm32-unknown-unknown --profile dist --features all-formats
npm test
```

To test the Node-API addon, build it in `bindings/node/native` and set `WEAVON_NATIVE_PATH` to a copy of the library whose name ends in `.node`.

```sh
cd bindings/node/native
cargo build --release
cp target/release/libweavon_napi.dylib /tmp/weavon.node # On Linux, copy libweavon_napi.so.
cd ../../..
WEAVON_NATIVE_PATH=/tmp/weavon.node WEAVON_EXPECT_BACKEND=native node --test bindings/node/tests/*.mjs
```

## License

MIT OR Apache-2.0
