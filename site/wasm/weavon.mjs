// The ES module wrapper of the Weavon WebAssembly module.
//
// It needs no npm package. It uses only `WebAssembly`, `TextEncoder` and
// `TextDecoder`, so it runs in browsers, Node.js, Deno and Bun.
//
//   import { createWeavon } from "./weavon.mjs";
//   const weavon = await createWeavon(fetch("weavon_wasm.wasm"));
//   const html = weavon.convert({ input: "*hi*", to: "html" });
//
// `WeavonCore` makes the requests and reads the results. `WeavonWasm` sends
// the requests to the module. The Node.js package sends the same requests to
// its native addon.

/** The result codes of the module. */
export const ResultCode = Object.freeze({
  OK: 0,
  INVALID_ARG: 1,
  CONVERT: 2,
  PANIC: 3,
  UTF8: 4,
  CANCELLED: 5,
  TIMEOUT: 6,
});

/** The largest single input document plus media in bytes (16 MiB). */
export const MAX_INPUT_BYTES = 16 * 1024 * 1024;

/**
 * The largest serialized JSON request buffer in bytes that the module allocates
 * (32 MiB). This leaves headroom for base64 expansion or two diff inputs, but
 * two 16 MiB diff inputs exceed 32 MiB once JSON-encoded, so the combined
 * encoded request must stay within 32 MiB.
 */
export const MAX_REQUEST_BYTES = MAX_INPUT_BYTES * 2;

/** An error of the module. `code` is one of the `ResultCode` values. */
export class WeavonError extends Error {
  constructor(message, code, options) {
    super(message, options);
    this.name = "WeavonError";
    this.code = code;
  }
}

/** Stops the calls that get it as `cancelToken`. */
export class CancelToken {
  #cancelled = false;

  cancel() {
    this.#cancelled = true;
  }

  get isCancelled() {
    return this.#cancelled;
  }
}

const REQUIRED_EXPORTS = [
  "memory",
  "weavon_wasm_alloc",
  "weavon_wasm_dealloc",
  "weavon_wasm_add_part",
  "weavon_wasm_result_code",
  "weavon_wasm_result_ptr",
  "weavon_wasm_result_len",
  "weavon_wasm_result_free",
  "weavon_wasm_version",
  "weavon_wasm_sniff_format",
  "weavon_wasm_convert",
  "weavon_wasm_diff",
  "weavon_wasm_chunk",
  "weavon_wasm_lint",
  "weavon_wasm_inspect",
  "weavon_wasm_extract",
  "weavon_wasm_check",
];

// The request field of each camel-case option. The wrapper sends other keys
// without a change, so the module rejects a key that it does not know. The
// map has no prototype, so a key such as `toString` is not a field name.
const FIELD_NAMES = Object.freeze(
  Object.assign(Object.create(null), {
    inputBase64: "input_base64",
    compatMode: "compat_mode",
    htmlMathMethod: "html_math_method",
    sourceDateEpoch: "source_date_epoch",
    pdfEngine: "pdf_engine",
    mainContent: "main_content",
    baseUrl: "base_url",
    tableOfContents: "table_of_contents",
    tocDepth: "toc_depth",
    numberSections: "number_sections",
    numberOffset: "number_offset",
    shiftHeadingLevelBy: "shift_heading_level_by",
    tabStop: "tab_stop",
    stripComments: "strip_comments",
    preserveTabs: "preserve_tabs",
    highlightStyle: "highlight_style",
    syntaxHighlighting: "syntax_highlighting",
    defaultImageExtension: "default_image_extension",
    sectionDivs: "section_divs",
    emailObfuscation: "email_obfuscation",
    idPrefix: "id_prefix",
    identifierPrefix: "identifier_prefix",
    titlePrefix: "title_prefix",
    topLevelDivision: "top_level_division",
    referenceLinks: "reference_links",
    referenceLocation: "reference_location",
    setextHeaders: "setext_headers",
    htmlQTags: "html_q_tags",
    slideLevel: "slide_level",
    listOfFigures: "list_of_figures",
    listOfTables: "list_of_tables",
    trackChanges: "track_changes",
    indentedCodeClasses: "indented_code_classes",
    citeMethod: "cite_method",
    listTables: "list_tables",
    figureCaptionPosition: "figure_caption_position",
    tableCaptionPosition: "table_caption_position",
    maxTokens: "max_tokens",
    overlapTokens: "overlap_tokens",
    templateName: "template_name",
    citationAbbreviations: "citation_abbreviations",
    enableInclude: "enable_include",
    oldFormat: "old_format",
    newFormat: "new_format",
    replaceAll: "replace_all",
    expectSha256: "expect_sha256",
  }),
);

// Mutually exclusive request fields that map to the same underlying option.
const EXCLUSIVE_FIELDS = Object.freeze([
  ["compat", "compat_mode"],
  ["math", "html_math_method"],
  ["toc", "table_of_contents"],
  ["highlight_style", "syntax_highlighting"],
  ["id_prefix", "identifier_prefix"],
]);

// The options that stay in this process.
const HOST_OPTIONS = new Set(["readFile", "fetch", "progress", "cancelToken", "signal", "timeoutMs"]);

// The diff formats with binary output.
const BINARY_DIFF_FORMATS = new Set(["pdf", "docx"]);

const MAX_TIMEOUT_MS = 2 ** 31 - 1;

const encoder = new TextEncoder();
const textDecoder = new TextDecoder("utf-8");
const strictDecoder = new TextDecoder("utf-8", { fatal: true });

function invalid(message, options) {
  return new WeavonError(message, ResultCode.INVALID_ARG, options);
}

function errorText(error) {
  return error instanceof Error ? error.message : String(error);
}

/** Returns `true` for binary data: an `ArrayBuffer` or a typed array. */
function isBinary(value) {
  return value instanceof ArrayBuffer || ArrayBuffer.isView(value);
}

/** Returns the bytes of a string or binary input. */
function toBytes(input, name) {
  if (typeof input === "string") {
    return encoder.encode(input);
  }
  if (input instanceof Uint8Array) {
    return input;
  }
  if (input instanceof ArrayBuffer) {
    return new Uint8Array(input);
  }
  if (ArrayBuffer.isView(input)) {
    return new Uint8Array(input.buffer, input.byteOffset, input.byteLength);
  }
  throw invalid(`${name} must be a string, an ArrayBuffer or a typed array.`);
}

/** Decodes standard base64 text into a `Uint8Array`. */
function decodeBase64(text) {
  if (typeof globalThis.Buffer === "function") {
    const buf = globalThis.Buffer.from(text, "base64");
    return new Uint8Array(buf.buffer, buf.byteOffset, buf.byteLength);
  }
  return Uint8Array.from(atob(text), (character) => character.charCodeAt(0));
}

// ---------------------------------------------------------------------------
// The callbacks of one call

const READ_FILE = 1;
const FETCH = 2;
const FILTER = 3;
const PROGRESS = 4;
const POLL = 5;

const REPLIED = 0;
const FAILED = 1;
const NOT_FOUND = 2;

/**
 * The callbacks and the stop conditions of one call. A backend asks for a
 * callback with `call` or `callAsync`. The reply has a `status`, and it has
 * `body` and `info` as text or bytes.
 */
export class HostCalls {
  #options;
  #filters;
  #deadline;
  #error = null;
  #progressFailed = false;

  constructor(options, filters) {
    for (const name of ["readFile", "fetch", "progress"]) {
      if (options[name] !== undefined && typeof options[name] !== "function") {
        throw invalid(`${name} must be a function.`);
      }
    }
    const { timeoutMs } = options;
    if (timeoutMs !== undefined && !(Number.isInteger(timeoutMs) && timeoutMs >= 1 && timeoutMs <= MAX_TIMEOUT_MS)) {
      throw invalid(`timeoutMs must be a whole number from 1 to ${MAX_TIMEOUT_MS}.`);
    }
    this.#options = options;
    this.#filters = filters;
    this.#deadline = timeoutMs === undefined ? Infinity : performance.now() + timeoutMs;
  }

  /** The callbacks that this call has, as a bit for each number. */
  get hooks() {
    const { readFile, fetch, progress } = this.#options;
    return (
      (readFile ? 1 << READ_FILE : 0) |
      (fetch ? 1 << FETCH : 0) |
      (this.#filters.size > 0 ? 1 << FILTER : 0) |
      (progress ? 1 << PROGRESS : 0) |
      (this.canStop ? 1 << POLL : 0)
    );
  }

  /** Whether the caller can stop this call. */
  get canStop() {
    const { cancelToken, signal, timeoutMs } = this.#options;
    return cancelToken !== undefined || signal !== undefined || timeoutMs !== undefined;
  }

  get cancelToken() {
    return this.#options.cancelToken;
  }

  /** The rest of the time limit in milliseconds, or `undefined` with no limit. */
  get remainingMs() {
    return this.#deadline === Infinity ? undefined : Math.max(0, this.#deadline - performance.now());
  }

  /** Returns 0, or the result code of the reason to stop. */
  poll() {
    const { cancelToken, signal } = this.#options;
    if (performance.now() >= this.#deadline || (signal?.aborted && signal.reason?.name === "TimeoutError")) {
      return ResultCode.TIMEOUT;
    }
    return cancelToken?.isCancelled || signal?.aborted ? ResultCode.CANCELLED : 0;
  }

  /** Throws when the call must stop. */
  throwIfStopped() {
    const code = this.poll();
    if (code !== 0) {
      throw this.#stopError(code);
    }
  }

  #stopError(code) {
    const text = code === ResultCode.TIMEOUT ? "The call passed its time limit." : "The conversion was cancelled.";
    return new WeavonError(text, code, { cause: this.#options.signal?.reason });
  }

  /**
   * Returns the promise `stopped`, which rejects when the call must stop, and
   * the function `clear`, which ends the watch.
   */
  watch() {
    const { cancelToken, signal } = this.#options;
    let stop;
    const stopped = new Promise((_, reject) => {
      stop = (code) => reject(this.#stopError(code));
    });
    stopped.catch(() => {});
    const look = () => this.poll() !== 0 && stop(this.poll());
    const timer =
      this.#deadline === Infinity
        ? undefined
        : setTimeout(() => stop(ResultCode.TIMEOUT), this.#deadline - performance.now());
    const interval = cancelToken === undefined ? undefined : setInterval(look, 1);
    signal?.addEventListener("abort", look, { once: true });
    const clear = () => {
      clearTimeout(timer);
      clearInterval(interval);
      signal?.removeEventListener("abort", look);
    };
    return { stopped, clear };
  }

  call(hook, argument, payload) {
    try {
      const value = this.#run(hook, argument, payload);
      if (isPromise(value) || isResponse(value)) {
        Promise.resolve(value).catch(() => {});
        throw invalid("a callback returned a promise. Use a method whose name ends in Async.");
      }
      return this.#reply(hook, value);
    } catch (error) {
      return this.#failed(hook, error);
    }
  }

  async callAsync(hook, argument, payload) {
    try {
      return this.#reply(hook, await settle(this.#run(hook, argument, payload)));
    } catch (error) {
      return this.#failed(hook, error);
    }
  }

  #run(hook, argument, payload) {
    const { readFile, fetch, progress } = this.#options;
    switch (hook) {
      case READ_FILE:
        return readFile(payload, { maxBytes: argument });
      case FETCH:
        return fetch(payload, { maxBytes: argument });
      case FILTER: {
        const { filter, to } = this.#filters.get(argument);
        const document = JSON.parse(payload);
        const result = filter(document, { index: argument, to });
        return isPromise(result) ? result.then((changed) => changed ?? document) : (result ?? document);
      }
      default:
        progress({ fileIndex: undefined, fileTotal: undefined, message: undefined, ...JSON.parse(payload) });
        return undefined;
    }
  }

  #reply(hook, value) {
    if (hook === PROGRESS) {
      return { status: REPLIED };
    }
    if (hook === FILTER) {
      return { status: REPLIED, body: JSON.stringify(value) };
    }
    if (value === undefined || value === null) {
      return { status: NOT_FOUND, info: "the callback gave no data" };
    }
    if (hook === READ_FILE || typeof value === "string" || isBinary(value)) {
      return { status: REPLIED, body: toBytes(value, "the result of the callback") };
    }
    return { status: REPLIED, body: toBytes(value.body, "the body"), info: value.contentType ?? "" };
  }

  #failed(hook, error) {
    if (hook === READ_FILE && error?.code === "ENOENT") {
      return { status: NOT_FOUND };
    }
    this.#error ??= error;
    this.#progressFailed ||= hook === PROGRESS;
    return { status: FAILED, info: errorText(error) };
  }

  /** Returns the data of a result, or throws its error. */
  finish({ code, data }) {
    if (this.#progressFailed) {
      throw new WeavonError(`progress callback failed: ${errorText(this.#error)}`, ResultCode.CONVERT, {
        cause: this.#error,
      });
    }
    if (code === ResultCode.OK) {
      return data;
    }
    if (code === ResultCode.CANCELLED || code === ResultCode.TIMEOUT) {
      throw this.#stopError(this.poll() || code);
    }
    throw new WeavonError(errorMessage(data), code, this.#error === null ? undefined : { cause: this.#error });
  }
}

/**
 * The callbacks of one run of an operation that runs again after its callbacks
 * have results, because the module cannot wait for a promise. `call` gives the
 * replies of the earlier runs, and it collects the other requests in `asks`.
 * `report` gets the progress events after the first `reported` ones.
 */
class Replay {
  hooks;
  poll;
  asks = new Map();
  #replies;
  #reported;
  #report;

  constructor(hooks, poll, { replies, reported }, report) {
    this.hooks = hooks;
    this.poll = poll;
    this.#replies = replies;
    this.#reported = reported;
    this.#report = report;
  }

  call(hook, argument, payload) {
    if (hook === PROGRESS) {
      this.#reported -= 1;
      return this.#reported >= 0 ? { status: REPLIED } : this.#report(payload);
    }
    const key = `${hook} ${hook === FILTER ? argument : ""} ${payload}`;
    const reply = this.#replies.get(key);
    if (reply !== undefined) {
      return reply;
    }
    this.asks.set(key, [hook, argument, payload]);
    return { status: FAILED, info: "the callback has no result yet" };
  }
}

/**
 * Runs an operation until each callback has its result. `run` gets the replies
 * and the number of reported events, and it gives `{ asks, result }`.
 */
async function replay(host, stopped, run) {
  const past = { replies: new Map(), reported: 0 };
  for (;;) {
    const { asks, result } = await run(past);
    if (asks.size === 0) {
      return result;
    }
    const answers = [...asks].map(async ([key, ask]) => past.replies.set(key, await host.callAsync(...ask)));
    await Promise.race([Promise.all(answers), stopped]);
  }
}

function isPromise(value) {
  return typeof value?.then === "function";
}

function isResponse(value) {
  return typeof Response !== "undefined" && value instanceof Response;
}

/** Waits for a value and reads the body of a `Response`. */
async function settle(promise) {
  const value = await promise;
  if (!isResponse(value)) {
    return value;
  }
  if (!value.ok) {
    throw new Error(`HTTP status ${value.status}`);
  }
  return { body: await value.arrayBuffer(), contentType: value.headers.get("content-type") ?? undefined };
}

function errorMessage(data) {
  const text = textDecoder.decode(data);
  try {
    return JSON.parse(text).error ?? text;
  } catch {
    return text;
  }
}

// ---------------------------------------------------------------------------
// The request of one call

function filesByPath(name, value) {
  if (value === null || typeof value !== "object" || Array.isArray(value) || isBinary(value)) {
    throw invalid(`the ${name} option must be an object that maps paths to files.`);
  }
  return Object.entries(value);
}

/**
 * Splits the options of an operation into the JSON request `body`, the binary
 * `parts` and the `host` callbacks. Two options for one request field, such
 * as `maxTokens` and `max_tokens`, are an error.
 */
function prepareCall(options, documents) {
  if (options === null || typeof options !== "object" || Array.isArray(options)) {
    throw invalid("the options must be an object.");
  }
  // The request has no prototype, so a `__proto__` key is a plain field.
  const fields = Object.create(null);
  const keyByField = Object.create(null);
  const parts = new Map();
  const filters = new Map();
  const hostOptions = {};
  for (const [key, value] of Object.entries(options)) {
    if (value === undefined) {
      continue;
    }
    if (HOST_OPTIONS.has(key)) {
      hostOptions[key] = value;
      continue;
    }
    const field = Object.hasOwn(FIELD_NAMES, key) ? FIELD_NAMES[key] : key;
    if (Object.hasOwn(keyByField, field)) {
      throw invalid(`the options give the request field "${field}" two times.`);
    }
    keyByField[field] = key;
    if (documents.includes(field)) {
      parts.set(field, toBytes(value, field));
    } else if (field === "referenceDoc") {
      parts.set("reference_doc", toBytes(value, "referenceDoc"));
    } else if (field === "media") {
      fields.media = {};
      for (const [path, file] of filesByPath("media", value)) {
        if (isBinary(file)) {
          parts.set(`media/${path}`, toBytes(file, path));
        } else {
          fields.media[path] = file;
        }
      }
    } else if (field === "files") {
      for (const [path, file] of filesByPath("files", value)) {
        parts.set(`files/${path}`, toBytes(file, path));
      }
    } else if (field === "bibliography") {
      fields.bibliography = [value].flat();
    } else if (field === "filters") {
      fields.filters = [value].flat().map((filter, index) => filterStep(filter, index, options.to, parts, filters));
    } else {
      fields[field] = value;
    }
  }
  if (keyByField.input_base64 !== undefined && keyByField.input !== undefined) {
    throw invalid("give input or inputBase64, not both.");
  }
  for (const [first, second] of EXCLUSIVE_FIELDS) {
    if (keyByField[first] !== undefined && keyByField[second] !== undefined) {
      throw invalid(`give ${keyByField[first]} or ${keyByField[second]}, not both.`);
    }
  }
  const body = encoder.encode(JSON.stringify(fields));
  return { fields, body, parts, host: new HostCalls(hostOptions, filters) };
}

/** Returns the request field of one entry of `filters`. */
function filterStep(filter, index, to, parts, filters) {
  if (typeof filter === "function") {
    filters.set(index, { filter, to });
    return { type: "host", name: filter.name || undefined };
  }
  if (filter === "citeproc") {
    return { type: "citeproc" };
  }
  if (isBinary(filter?.wasm)) {
    parts.set(`filters/${index}`, toBytes(filter.wasm, "wasm"));
    return { type: "wasm", name: filter.name };
  }
  if (typeof filter?.lua === "string") {
    return { type: "lua", name: filter.name, source: filter.lua };
  }
  throw invalid('each filter must be a function, "citeproc", { wasm: bytes } or { lua: source }.');
}

// ---------------------------------------------------------------------------
// The operations

const json = (data) => JSON.parse(textDecoder.decode(data));

function decodeText(data, { to }) {
  try {
    return strictDecoder.decode(data);
  } catch {
    throw invalid(`the "${to}" output is binary. Use convertBytes for binary output.`);
  }
}

function decodeOutput({ output, output_base64: encoded, ...rest }) {
  return { output: encoded === undefined ? output : decodeBase64(encoded), ...rest };
}

// The operation and the decoder of each method.
const METHODS = Object.freeze({
  formats: ["formats", json],
  convert: ["convert", decodeText],
  convertBytes: ["convert", (data) => data],
  convertWithLog: ["convert_with_log", (data) => decodeOutput(json(data))],
  convertBytesWithLog: [
    "convert_with_log",
    (data) => {
      const result = decodeOutput(json(data));
      return { ...result, output: toBytes(result.output, "output") };
    },
  ],
  diff: ["diff", (data, { to }) => (BINARY_DIFF_FORMATS.has(to) ? data : textDecoder.decode(data))],
  chunk: [
    "chunk",
    (data) =>
      textDecoder
        .decode(data)
        .split("\n")
        .filter((line) => line.length > 0)
        .map((line) => JSON.parse(line)),
  ],
  lint: ["lint", (data, { format }) => (format === "human" ? textDecoder.decode(data) : json(data))],
  inspect: ["inspect", json],
  extract: ["extract", json],
  check: ["check", json],
  edit: ["edit", (data) => decodeOutput(json(data))],
});

// The options that hold a document. In `edit`, `old` and `new` are the texts.
const DOCUMENTS = ["input"];
const DIFF_DOCUMENTS = ["old", "new"];

/**
 * The operations of Weavon on one backend. A backend has `send(operation,
 * call)` or `sendAsync(operation, call)`. Each one gives `{ code, data }`.
 */
export class WeavonCore {
  /** Runs the method `name` in this thread. */
  call(name, options) {
    const [operation, decode] = METHODS[name];
    const call = prepareCall(options, name === "diff" ? DIFF_DOCUMENTS : DOCUMENTS);
    call.host.throwIfStopped();
    return decode(call.host.finish(this.send(operation, call)), options);
  }

  /** Runs the method `name`. The callbacks can return promises. */
  async callAsync(name, options) {
    const [operation, decode] = METHODS[name];
    const call = prepareCall(options, name === "diff" ? DIFF_DOCUMENTS : DOCUMENTS);
    call.host.throwIfStopped();
    return decode(call.host.finish(await this.sendAsync(operation, call)), options);
  }

  /** Returns the version, the Pandoc version and the Cargo features. */
  version() {
    const { data } = this.send("version", {});
    return json(data);
  }

  /** Returns the format names that `from` and `to` accept, as `{ input, output }`. */
  formats(options = {}) {
    return this.call("formats", options);
  }

  formatsAsync(options = {}) {
    return this.callAsync("formats", options);
  }

  /**
   * Returns the detected input format of the bytes, or `null` when no format
   * signature matches (plain text and Markdown return `null`; `convert` defaults
   * to `"markdown"`).
   */
  sniffFormat(input) {
    const body = toBytes(input, "input");
    const { code, data } = this.send("sniff_format", { body });
    if (code !== ResultCode.OK) {
      throw new WeavonError(errorMessage(data), code);
    }
    return json(data).format;
  }

  /** Converts a document and returns the output text. Use `convertBytes` for binary output. */
  convert(options) {
    return this.call("convert", options);
  }

  /** Converts a document and returns the output bytes. */
  convertBytes(options) {
    return this.call("convertBytes", options);
  }

  /**
   * Converts a document and returns `{ output, log, diagnostics }`. The output is
   * a string for text formats or a `Uint8Array` for binary formats. The Pandoc
   * log and Weavon diagnostics are separate arrays.
   */
  convertWithLog(options) {
    return this.call("convertWithLog", options);
  }

  /**
   * Converts a document and returns `{ output, log, diagnostics }` with `output`
   * always as a `Uint8Array`.
   */
  convertBytesWithLog(options) {
    return this.call("convertBytesWithLog", options);
  }

  /** Compares two documents. A PDF or DOCX diff gives bytes, other formats give text. */
  diff(options) {
    return this.call("diff", options);
  }

  /** Splits a document into chunks for retrieval. */
  chunk(options) {
    return this.call("chunk", options);
  }

  /** Checks a document. The `human` format gives text, `json` and `sarif` give parsed JSON. */
  lint(options) {
    return this.call("lint", options);
  }

  /** Returns the format, the outline and the address of each top-level block. */
  inspect(options) {
    return this.call("inspect", options);
  }

  /** Returns the text of the document, or of the part at `address`. */
  extract(options) {
    return this.call("extract", options);
  }

  /** Does the same as `extract`. The program and the MCP server use this name. */
  read(options) {
    return this.extract(options);
  }

  /** Checks a document and returns each finding with its block address. */
  check(options) {
    return this.call("check", options);
  }

  /** Replaces the text `old` with `new` and returns `{ output, receipt }`. */
  edit(options) {
    return this.call("edit", options);
  }
}

// Each operation on a document also has a method whose name ends in Async.
for (const name of [...Object.keys(METHODS).filter((key) => key !== "formats"), "read"]) {
  const method = name === "read" ? "extract" : name;
  Object.defineProperty(WeavonCore.prototype, `${name}Async`, {
    value(options) {
      return this.callAsync(method, options);
    },
  });
}

// ---------------------------------------------------------------------------
// The WebAssembly backend

/** One instance of the module and the callbacks of its running call. */
class Runtime {
  exports = null;
  host = null;
  failure = null;
  #panic = null;

  static start(module) {
    const runtime = new Runtime();
    runtime.exports = new WebAssembly.Instance(module, runtime.#imports(module)).exports;
    return runtime;
  }

  static async load(module) {
    const runtime = new Runtime();
    const instance = await WebAssembly.instantiate(module, runtime.#imports(module));
    runtime.exports = instance.exports;
    return runtime;
  }

  // The Rust dependency graph links some `wasm-bindgen` symbols that the
  // operations never call. Each one gets a function that throws, so the module
  // instantiates without the `wasm-bindgen` glue code.
  #imports(module) {
    const host = {
      hooks: () => this.host?.hooks ?? 0,
      poll: () => this.host.poll(),
      call: (hook, argument, pointer, length, reply) => this.#call(hook, argument >>> 0, pointer, length, reply >>> 0),
      panicked: (pointer, length) => {
        this.#panic = textDecoder.decode(this.view(pointer, length));
      },
    };
    const imports = { weavon_host: host };
    for (const { module: name, name: field, kind } of WebAssembly.Module.imports(module)) {
      if (kind === "function" && name === "weavon_host" && Object.hasOwn(host, field)) {
        continue;
      }
      if (kind !== "function" || !name.startsWith("__wbindgen")) {
        throw invalid(`the module needs the import ${name}.${field}, and weavon.mjs does not have it.`);
      }
      imports[name] ??= {};
      imports[name][field] = () => {
        throw new WeavonError(`the module called ${name}.${field}, which is not available.`, ResultCode.PANIC);
      };
    }
    return imports;
  }

  /**
   * Returns a view of linear memory. A `memory.grow` in the module makes old
   * views empty, so each access makes a new view.
   */
  view(pointer, length) {
    return new Uint8Array(this.exports.memory.buffer, pointer >>> 0, length >>> 0);
  }

  /**
   * Copies bytes into a new buffer of the module and returns its pointer. No
   * bytes give a null pointer.
   */
  copyIn(bytes) {
    if (bytes.length === 0) {
      return 0;
    }
    if (bytes.length > MAX_REQUEST_BYTES) {
      throw invalid(`the request is larger than the limit of ${MAX_REQUEST_BYTES} bytes.`);
    }
    const pointer = this.guard(() => this.exports.weavon_wasm_alloc(bytes.length)) >>> 0;
    if (pointer === 0) {
      throw invalid(`the module could not allocate ${bytes.length} bytes.`);
    }
    this.view(pointer, bytes.length).set(bytes);
    return pointer;
  }

  /** Gives a binary part of the next request to the module, which frees it. */
  addPart(name, bytes) {
    const nameBytes = encoder.encode(name);
    const pointer = this.copyIn(bytes);
    const namePointer = this.copyIn(nameBytes);
    this.guard(() => this.exports.weavon_wasm_add_part(namePointer, nameBytes.length, pointer, bytes.length));
  }

  #call(hook, argument, pointer, length, reply) {
    const { status, body, info } = this.host.call(hook, argument, textDecoder.decode(this.view(pointer, length)));
    if (this.failure !== null) {
      throw this.failure;
    }
    const written = [body ?? "", info ?? ""].flatMap((value) => {
      const bytes = toBytes(value, "a reply");
      return [this.copyIn(bytes), bytes.length];
    });
    new Uint32Array(this.exports.memory.buffer, reply, 4).set(written);
    return status;
  }

  /**
   * Calls into the module. A trap (for example a Rust panic, which aborts on
   * `wasm32-unknown-unknown`) or an exception from an import can leave the
   * module in a bad state, so nothing calls this instance again.
   */
  guard(call) {
    try {
      return call();
    } catch (error) {
      if (this.failure === null) {
        this.failure =
          error instanceof WeavonError
            ? error
            : new WeavonError(`Weavon stopped on an internal error: ${this.#panic ?? errorText(error)}`, ResultCode.PANIC, {
                cause: error,
              });
      }
      throw this.failure;
    }
  }

  /** Runs one cleanup call when the instance has not failed. */
  cleanup(call) {
    if (this.failure === null) {
      try {
        this.guard(call);
      } catch {
        // The error of the operation stays the error that the caller gets.
      }
    }
  }
}

/**
 * One loaded Weavon module. Make it with `createWeavon`. After an internal
 * error, the next call starts a new instance of the module.
 */
export class WeavonWasm extends WeavonCore {
  #runtime;
  #module;

  constructor(instance, module = null) {
    super();
    let runtime = instance;
    if (!(instance instanceof Runtime)) {
      runtime = new Runtime();
      runtime.exports = instance.exports;
    }
    for (const name of REQUIRED_EXPORTS) {
      if (!(name in runtime.exports)) {
        throw invalid(`the module has no export ${name}.`);
      }
    }
    this.#runtime = runtime;
    this.#module = module;
  }

  /** The compiled module, for example for `createWeavonWorker`. */
  get module() {
    return this.#module;
  }

  /**
   * Starts a new instance of the module. After an internal error, a call does
   * this itself, but the main thread of some browsers refuses a large module
   * in a synchronous call.
   */
  async restart() {
    if (this.#module === null) {
      throw this.#stopped("Make a new instance with createWeavon.");
    }
    this.#runtime = await Runtime.load(this.#module);
  }

  #stopped(advice, cause = this.#runtime.failure) {
    const detail = this.#runtime.failure?.message ?? "no failure";
    return new WeavonError(`the module stopped after an internal error (${detail}). ${advice}`, ResultCode.PANIC, { cause });
  }

  #ready() {
    if (this.#runtime.failure !== null) {
      if (this.#module === null) {
        throw this.#stopped("Make a new instance with createWeavon.");
      }
      try {
        this.#runtime = Runtime.start(this.#module);
      } catch (error) {
        throw this.#stopped("Start it again with `await weavon.restart()`.", error);
      }
    }
    return this.#runtime;
  }

  /**
   * Runs one operation. It copies the request into linear memory, calls the
   * export, copies the result out and frees both buffers.
   */
  send(operation, call) {
    const runtime = this.#ready();
    const { exports } = runtime;
    const name = `weavon_wasm_${operation}`;
    if (!(name in exports)) {
      throw invalid(`the module has no export ${name}.`);
    }
    const { body, parts = new Map(), host = null } = call;
    const outer = runtime.host;
    runtime.host = host;
    let pointer = 0;
    let result = 0;
    try {
      for (const [part, bytes] of parts) {
        runtime.addPart(part, bytes);
      }
      pointer = body === undefined ? 0 : runtime.copyIn(body);
      result = runtime.guard(() => (body === undefined ? exports[name]() : exports[name](pointer, body.length))) >>> 0;
      return runtime.guard(() => ({
        code: exports.weavon_wasm_result_code(result),
        data: runtime.view(exports.weavon_wasm_result_ptr(result), exports.weavon_wasm_result_len(result)).slice(),
      }));
    } finally {
      runtime.host = outer;
      if (result !== 0) {
        runtime.cleanup(() => exports.weavon_wasm_result_free(result));
      } else {
        runtime.cleanup(() => exports.weavon_wasm_add_part(0, 0, 0, 0));
      }
      if (pointer !== 0) {
        runtime.cleanup(() => exports.weavon_wasm_dealloc(pointer, body.length));
      }
    }
  }

  /**
   * Runs one operation in this thread. The callbacks can return promises. The
   * method waits for them and runs the operation again with their results.
   */
  async sendAsync(operation, call) {
    const { host } = call;
    const { stopped, clear } = host.watch();
    try {
      return await replay(host, stopped, async (past) => {
        if (this.#runtime.failure !== null) {
          await this.restart();
        }
        const run = new Replay(host.hooks, () => host.poll(), past, (event) => {
          past.reported += 1;
          return host.call(PROGRESS, 0, event);
        });
        return { result: this.send(operation, { ...call, host: run }), asks: run.asks };
      });
    } finally {
      clear();
    }
  }
}

// ---------------------------------------------------------------------------
// The WebAssembly backend in worker threads

const MAX_WORKERS = 4;

function deferred() {
  const parts = {};
  parts.promise = new Promise((resolve, reject) => Object.assign(parts, { resolve, reject }));
  return parts;
}

/** One worker thread of the browser or of Node.js. */
class Thread {
  #worker;
  #reply = null;
  #failure = null;

  constructor(worker, module) {
    this.#worker = worker;
    if (typeof worker.on === "function") {
      worker.on("message", (message) => this.#receive(message));
      worker.on("error", (error) => this.#fail(errorText(error)));
      worker.on("exit", (code) => this.#fail(`the worker stopped with exit code ${code}.`));
    } else {
      worker.onmessage = ({ data }) => this.#receive(data);
      worker.onerror = (event) => this.#fail(event.message ?? "the worker did not start.");
    }
    worker.postMessage({ module });
  }

  #receive(message) {
    if (message.event === undefined) {
      this.#reply?.resolve(message);
      return;
    }
    try {
      this.#reply?.onEvent(message.event);
    } catch (error) {
      this.#reply.reject(error);
    }
  }

  #fail(message) {
    this.#failure ??= new WeavonError(message, ResultCode.PANIC);
    this.#reply?.reject(this.#failure);
  }

  /** Sends a message and returns the reply. An idle thread does not keep Node.js alive. */
  async ask(message, onEvent) {
    if (this.#failure !== null) {
      throw this.#failure;
    }
    this.#reply = { ...deferred(), onEvent };
    this.#worker.ref?.();
    this.#worker.postMessage(message);
    try {
      return await this.#reply.promise;
    } finally {
      this.#reply = null;
      this.#worker.unref?.();
    }
  }

  /** Ends the thread. The promise of Node.js resolves when the thread has ended. */
  async terminate() {
    await this.#worker.terminate();
  }
}

/** Limits the number of calls that run at the same time. */
class Slots {
  #free;
  #waiting = [];

  constructor(count) {
    this.#free = count;
  }

  /**
   * Waits for a slot. `stopped` ends the wait when it rejects. With `first`,
   * a call that comes back from its callbacks goes before the new calls.
   */
  async take(stopped, first = false) {
    if (this.#free > 0) {
      this.#free -= 1;
      return;
    }
    const turn = deferred();
    this.#waiting[first ? "unshift" : "push"](turn);
    try {
      await Promise.race([turn.promise, stopped]);
    } catch (error) {
      turn.promise.then(() => this.give());
      throw error;
    }
  }

  give() {
    const next = this.#waiting.shift();
    if (next === undefined) {
      this.#free += 1;
    } else {
      next.resolve();
    }
  }
}

/**
 * The module in worker threads. It has the methods whose name ends in Async.
 * A stop ends the thread, so it does not wait for the module. Make it with
 * `createWeavonWorker`.
 */
export class WeavonWorker extends WeavonCore {
  #module;
  #spawn;
  #idle = [];
  #slots = new Slots(MAX_WORKERS);

  /** `spawn` returns a new worker that runs `serveWorker`. */
  constructor(module, spawn) {
    super();
    this.#module = module;
    this.#spawn = spawn;
  }

  send() {
    throw invalid("a worker has only the methods whose name ends in Async.");
  }

  async sendAsync(operation, { host, body, parts }) {
    const { stopped, clear } = host.watch();
    const request = { operation, body, parts, hooks: host.hooks };
    try {
      return await replay(host, stopped, async (past) => {
        await this.#slots.take(stopped, past.replies.size > 0);
        return this.#run({ ...request, past }, stopped, (event) => {
          past.reported += 1;
          host.call(PROGRESS, 0, event);
          host.finish({ code: ResultCode.OK });
        });
      });
    } finally {
      clear();
    }
  }

  /** Runs a message in a thread. An error or a stop ends the thread, and then the slot is free. */
  async #run(message, stopped, onEvent) {
    let thread;
    try {
      thread = this.#idle.pop() ?? new Thread(this.#spawn(), this.#module);
      const reply = await Promise.race([thread.ask(message, onEvent), stopped]);
      this.#idle.push(thread);
      this.#slots.give();
      return reply;
    } catch (error) {
      Promise.resolve(thread?.terminate()).then(() => this.#slots.give());
      throw error;
    }
  }

  /** Ends the idle threads. A later call starts a new one. */
  async close() {
    await Promise.all(this.#idle.splice(0).map((thread) => thread.terminate()));
  }
}

/**
 * A small module, and a complete module that loads on the first call that
 * needs it. It has the methods whose name ends in Async. Make it with
 * `createWeavonOnDemand`.
 */
export class WeavonOnDemand extends WeavonCore {
  #small;
  #names;
  #loadComplete;
  #complete = null;

  constructor(small, names, loadComplete) {
    super();
    this.#small = small;
    this.#names = names;
    this.#loadComplete = loadComplete;
  }

  /** Loads the complete module before a call needs it. A failed load starts again on the next call. */
  load() {
    this.#complete ??= Promise.resolve()
      .then(this.#loadComplete)
      .catch((error) => {
        this.#complete = null;
        throw error;
      });
    return this.#complete;
  }

  send() {
    throw invalid("a client with an on-demand module has only the methods whose name ends in Async.");
  }

  async sendAsync(operation, call) {
    const { stopped, clear } = call.host.watch();
    let core;
    try {
      core = await Promise.race([this.#choose(operation, call), stopped]);
    } finally {
      clear();
    }
    return core.sendAsync(operation, call);
  }

  async #choose(operation, { fields, parts }) {
    const citeproc = fields.citeproc || fields.filters?.some(({ type }) => type === "citeproc");
    const known = operation !== "formats" && !citeproc && (await this.#formats(fields, parts)).every((name) => this.#has(name));
    return known ? this.#small : this.load();
  }

  /** Returns each format that the request names, and the format of the input when it names none. */
  async #formats({ from, to, old_format: oldFormat, new_format: newFormat, input_base64: encoded }, parts) {
    const names = [to];
    const documents = [
      [from, encoded === undefined ? parts.get("input") : decodeBase64(encoded)],
      [oldFormat ?? from, parts.get("old")],
      [newFormat ?? from, parts.get("new")],
    ];
    for (const [name, body] of documents) {
      if (body !== undefined) {
        names.push(name || (await this.#sniff(body)));
      }
    }
    return names.filter((name) => typeof name === "string");
  }

  async #sniff(body) {
    const { data } = await this.#small.sendAsync("sniff_format", { body, host: new HostCalls({}, new Map()) });
    return json(data).format;
  }

  /** Whether the small module has the format of a name such as `html` or `markdown-smart`. */
  #has(name) {
    return this.#names.has(name) || [...this.#names].some((known) => name.startsWith(`${known}+`) || name.startsWith(`${known}-`));
  }
}

/**
 * Returns a client that runs each call on `small`, and loads the complete
 * module on the first call that needs a format or citations that `small` does
 * not have. `small` is a `WeavonWasm` or a `WeavonWorker`, and `loadComplete`
 * returns a promise of one.
 */
export async function createWeavonOnDemand(small, loadComplete) {
  const { input, output } = await small.formatsAsync();
  return new WeavonOnDemand(small, new Set([...input, ...output]), loadComplete);
}

/** Runs the calls of a `WeavonWorker` in its worker thread. */
export function serveWorker(port) {
  let weavon;
  const receive = ({ module, operation, hooks, past, ...call }) => {
    if (module !== undefined) {
      weavon = createWeavonSync(module);
      return;
    }
    const host = new Replay(hooks & ~(1 << POLL), () => 0, past, (event) => {
      port.postMessage({ event });
      return { status: REPLIED };
    });
    let result;
    try {
      result = weavon.send(operation, { ...call, host });
    } catch (error) {
      const data = encoder.encode(JSON.stringify({ error: errorText(error) }));
      result = { code: error?.code ?? ResultCode.PANIC, data };
    }
    port.postMessage({ result, asks: host.asks });
  };
  if (typeof port.on === "function") {
    port.on("message", receive);
  } else {
    port.onmessage = ({ data }) => receive(data);
  }
}

function spawnWebWorker() {
  const source = `import { serveWorker } from ${JSON.stringify(import.meta.url)}; serveWorker(self);`;
  const url = URL.createObjectURL(new Blob([source], { type: "text/javascript" }));
  const worker = new Worker(url, { type: "module" });
  setTimeout(() => URL.revokeObjectURL(url), 60_000);
  return worker;
}

/**
 * Loads the module and returns a `WeavonWorker`. A page whose content security
 * policy refuses `blob:` workers gives `spawn`, a function that returns a
 * module worker whose script calls `serveWorker(self)`.
 */
export async function createWeavonWorker(source, { spawn = spawnWebWorker } = {}) {
  return new WeavonWorker(await compileModule(await source), spawn);
}

/**
 * Loads the module and returns a `WeavonWasm` instance.
 *
 * `source` is the bytes of the `.wasm` file (an `ArrayBuffer`, a typed
 * array or a `DataView`), a compiled `WebAssembly.Module`, a `Response`, or
 * a promise of a `Response`.
 */
export async function createWeavon(source) {
  const module = await compileModule(await source);
  return new WeavonWasm(await Runtime.load(module), module);
}

/**
 * Starts a compiled `WebAssembly.Module` in a synchronous call. The main
 * thread of some browsers refuses a large module here.
 */
export function createWeavonSync(module) {
  return new WeavonWasm(Runtime.start(module), module);
}

async function compileModule(source) {
  if (source instanceof WebAssembly.Module) {
    return source;
  }
  if (isResponse(source)) {
    if (!source.ok) {
      throw invalid(`could not load the module: HTTP status ${source.status}.`);
    }
    if (typeof WebAssembly.compileStreaming === "function") {
      try {
        return await WebAssembly.compileStreaming(source.clone());
      } catch (error) {
        // A server without the `application/wasm` type: read the bytes.
        if (!(error instanceof TypeError)) {
          throw error;
        }
      }
    }
    return WebAssembly.compile(await source.arrayBuffer());
  }
  if (isBinary(source)) {
    return WebAssembly.compile(source);
  }
  throw invalid("createWeavon needs the bytes of the .wasm file, a WebAssembly.Module or a Response.");
}
