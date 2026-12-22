// Weavon for Node.js and browsers. It converts documents in the process, with
// no subprocess and no npm dependency (ADR 29).
//
// In Node.js, each call runs in the Node-API addon (`weavon.node`) when the
// package has one for the platform, and else in the WebAssembly module
// (`weavon_wasm.wasm`). The two backends take the same requests.
//
//   import { convert, convertAsync, Document, loadWeavon, walk } from "weavon";
//   const html = convert("# Hi", { from: "markdown", to: "html" });
//   const docx = await convertAsync("# Hi", { from: "markdown", to: "docx", signal });

import { MAX_INPUT_BYTES, MAX_REQUEST_BYTES, ResultCode, WeavonError } from "./core.mjs";
import { walk } from "./ast.mjs";
import { CancelToken, addon, getDefaultCore, loadModule, readWasm } from "./src/backend.mjs";
import { Document } from "./src/document.mjs";
import { textOrBuffer, toBuffer } from "./src/output.mjs";

export * from "./ast.mjs";
export { createWeavonOnDemand, createWeavonWorker, serveWorker } from "./core.mjs";
export { CancelToken, Document, MAX_INPUT_BYTES, MAX_REQUEST_BYTES, ResultCode, WeavonError };

/** Returns `"native"` when the calls run in the Node-API addon, or `"wasm"`. */
export function backend() {
  return addon === null ? "wasm" : "native";
}

function invalid(message) {
  return new WeavonError(message, ResultCode.INVALID_ARG);
}

function refuseTimeout(options, asyncName) {
  if (options?.timeoutMs !== undefined) {
    throw invalid(`timeoutMs needs ${asyncName}.`);
  }
  return options;
}

const isOptions = (value, ...names) =>
  value !== null &&
  typeof value === "object" &&
  !ArrayBuffer.isView(value) &&
  !(value instanceof ArrayBuffer) &&
  names.some((name) => name in value);

/** Joins the arguments `(input, options)` or `({ input, ...options })`. */
function documentOptions(input, options) {
  const joined = options === undefined && isOptions(input, "input", "inputBase64") ? input : { ...options, input };
  if ((joined.input ?? joined.inputBase64 ?? null) === null) {
    throw invalid("give input or inputBase64.");
  }
  return joined;
}

function convertOptions(input, options) {
  const joined = documentOptions(input, options);
  if (typeof joined.to !== "string" || joined.to === "") {
    throw invalid('convert needs options with a "to" format.');
  }
  return joined;
}

function diffOptions(oldInput, newInput, options) {
  return newInput === undefined && isOptions(oldInput, "old") ? oldInput : { ...options, old: oldInput, new: newInput };
}

function chunkOptions(input, options) {
  const { overlap, ...joined } = documentOptions(input, options);
  return overlap === undefined ? joined : { ...joined, overlapTokens: joined.overlapTokens ?? overlap };
}

/** Returns the version, the Pandoc version and the features of the backend. */
export function version() {
  return getDefaultCore().version();
}

/** Returns the format names that `from` and `to` accept, as `{ input, output }`. */
export function formats(options) {
  return getDefaultCore().formats(options);
}

/** Converts a document. A text format gives a string, and a binary format gives a `Buffer`. */
export function convert(input, options) {
  const joined = refuseTimeout(convertOptions(input, options), "convertAsync");
  return textOrBuffer(getDefaultCore().convertBytes(joined), joined.to);
}

/** Converts a document outside the JavaScript thread, or on it when nothing can stop a WebAssembly call. */
export async function convertAsync(input, options) {
  const joined = convertOptions(input, options);
  return textOrBuffer(await getDefaultCore().convertBytesAsync(joined), joined.to);
}

function withBuffer({ output, ...rest }) {
  return { output: typeof output === "string" ? output : toBuffer(output), ...rest };
}

/** Converts a document and returns `{ output, log, diagnostics }`. */
export function convertWithLog(input, options) {
  return withBuffer(getDefaultCore().convertWithLog(refuseTimeout(convertOptions(input, options), "convertWithLogAsync")));
}

/** Does the work of `convertWithLog` as `convertAsync` does. */
export async function convertWithLogAsync(input, options) {
  return withBuffer(await getDefaultCore().convertWithLogAsync(convertOptions(input, options)));
}

/** Compares two documents block by block and word by word. */
export function diff(oldInput, newInput, options) {
  return getDefaultCore().diff(refuseTimeout(diffOptions(oldInput, newInput, options), "diffAsync"));
}

export async function diffAsync(oldInput, newInput, options) {
  return getDefaultCore().diffAsync(diffOptions(oldInput, newInput, options));
}

/** Splits a document into chunks for retrieval. */
export function chunk(input, options) {
  return getDefaultCore().chunk(refuseTimeout(chunkOptions(input, options), "chunkAsync"));
}

export async function chunkAsync(input, options) {
  return getDefaultCore().chunkAsync(chunkOptions(input, options));
}

/** Checks a document and returns its findings, or a SARIF object, or text for people. */
export function lint(input, options) {
  return getDefaultCore().lint(refuseTimeout(documentOptions(input, options), "lintAsync"));
}

export async function lintAsync(input, options) {
  return getDefaultCore().lintAsync(documentOptions(input, options));
}

/**
 * Returns the format, the metadata keys, the outline and the address of each
 * top-level block, for example `notes.md#b2`, `report.pdf#p14/b3` or
 * `book.xlsx#Summary/A1:C4`. A heading with a number that no other heading
 * has also has `section`, for example `notes.md#h4.2`. `source` sets SOURCE,
 * and its default is `-`.
 */
export function inspect(input, options) {
  return getDefaultCore().inspect(refuseTimeout(documentOptions(input, options), "inspectAsync"));
}

export async function inspectAsync(input, options) {
  return getDefaultCore().inspectAsync(documentOptions(input, options));
}

/** Returns the text of the document, or of the part at `address`. */
export function extract(input, options) {
  return getDefaultCore().extract(refuseTimeout(documentOptions(input, options), "extractAsync"));
}

export async function extractAsync(input, options) {
  return getDefaultCore().extractAsync(documentOptions(input, options));
}

/** Checks a document and returns each finding with the address of its block. */
export function check(input, options) {
  return getDefaultCore().check(refuseTimeout(documentOptions(input, options), "checkAsync"));
}

export async function checkAsync(input, options) {
  return getDefaultCore().checkAsync(documentOptions(input, options));
}

/** Replaces the text `old` with `new` and returns `{ output, receipt }`. */
export function edit(input, options) {
  return withBuffer(getDefaultCore().edit(refuseTimeout(documentOptions(input, options), "editAsync")));
}

export async function editAsync(input, options) {
  return withBuffer(await getDefaultCore().editAsync(documentOptions(input, options)));
}

// ---------------------------------------------------------------------------
// The client

/** One loaded Weavon module, with the AST methods. Make it with `createWeavon` or `loadWeavon`. */
export class WeavonClient {
  #core;

  constructor(core) {
    this.#core = core;
  }

  /** Returns the version, the Pandoc version and the Cargo features. */
  version() {
    return this.#core.version();
  }

  /** Returns the input format of the bytes, or `null` when no signature matches. */
  sniffFormat(input) {
    return this.#core.sniffFormat(input);
  }

  static {
    const names = ["formats", "convert", "convertBytes", "convertWithLog", "convertBytesWithLog", "diff"];
    for (const name of [...names, "chunk", "lint", "inspect", "extract", "read", "check", "edit"]) {
      const asyncName = `${name}Async`;
      this.prototype[name] = function (options) {
        return this.#core[name](refuseTimeout(options, asyncName));
      };
      this.prototype[asyncName] = function (options) {
        return this.#core[asyncName](options);
      };
    }
  }

  /** Reads a document into the Pandoc JSON AST in the process. */
  parse(input, options) {
    return JSON.parse(this.#core.convert({ ...options, input, to: "json" }));
  }

  /** Writes a Pandoc JSON AST document and returns the output text. */
  render(doc, options) {
    return this.#core.convert(renderRequest(doc, options));
  }

  /** Writes a Pandoc JSON AST document and returns the output bytes, for example PDF. */
  renderBytes(doc, options) {
    return this.#core.convertBytes(renderRequest(doc, options));
  }

  /**
   * Reads a document, applies a filter and writes the result, all in the
   * process. `filter` is a visitors object for `walk`, or an array of
   * visitors objects that run in order. The reader options, for example `from`
   * and `mainContent`, go to `parse`. `compat` and the callbacks go to `parse`
   * and `render`, so compat mode refuses the same input as `convert`. The
   * other options go to `render`.
   */
  transform(input, options) {
    const { filter, ...rest } = options ?? {};
    const names = Object.keys(rest);
    const pick = (keep) => Object.fromEntries(names.filter(keep).map((name) => [name, rest[name]]));
    let doc = this.parse(input, pick((name) => READS.has(name) || READS_AND_WRITES.has(name)));
    for (const visitor of filter === undefined ? [] : [filter].flat()) {
      doc = walk(doc, visitor);
    }
    return this.render(doc, pick((name) => !READS.has(name)));
  }
}

const READS = new Set([
  "from",
  "mainContent",
  "clean",
  "baseUrl",
  "stripComments",
  "preserveTabs",
  "defaultImageExtension",
  "trackChanges",
  "indentedCodeClasses",
  "enableInclude",
]);
const READS_AND_WRITES = new Set([
  "compat",
  "compatMode",
  "tabStop",
  "columns",
  "cancelToken",
  "signal",
  "readFile",
  "fetch",
  "files",
]);

function renderRequest(doc, options) {
  if (doc === null || typeof doc !== "object" || !Array.isArray(doc.blocks)) {
    throw invalid("render needs a Pandoc document with a blocks array.");
  }
  if (options === null || typeof options !== "object" || typeof options.to !== "string") {
    throw invalid('render needs options with a "to" format.');
  }
  if ("from" in options || "input" in options || "inputBase64" in options) {
    throw invalid("render reads the document as JSON. Remove from, input and inputBase64.");
  }
  return { ...options, input: JSON.stringify(doc), from: "json" };
}

/**
 * Loads the module and returns a `WeavonClient`.
 *
 * `source` is the bytes of the `.wasm` file, a compiled `WebAssembly.Module`,
 * a `Response`, or a promise of one of them. This function does not read
 * files, so it also runs in browsers.
 */
export async function createWeavon(source) {
  return new WeavonClient(await loadModule(source));
}

/**
 * Returns a `WeavonClient`. With no `source`, the client uses the Node-API
 * addon when the package has one, and else the module in `WEAVON_WASM_PATH` or
 * next to the package. `source` is a path, a `file:` URL or a source of
 * `createWeavon`.
 */
export async function loadWeavon(source) {
  const given = await source;
  if (given === undefined || given === null) {
    return new WeavonClient(addon === null ? await loadModule(readWasm()) : getDefaultCore());
  }
  return createWeavon(typeof given === "string" || given instanceof URL ? readWasm(given) : given);
}
