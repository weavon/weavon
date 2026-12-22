// The `Document` class. On the Node-API addon, it holds the document tree in
// Rust. On the WebAssembly module, it holds the Pandoc JSON tree.

import { ResultCode, WeavonError } from "../core.mjs";
import { stringify, walk } from "../ast.mjs";
import { addon, getDefaultCore } from "./backend.mjs";
import { textOrBuffer, toBuffer } from "./output.mjs";

const BLOCK_TYPES = new Set([
  "Plain", "Para", "LineBlock", "CodeBlock", "RawBlock", "BlockQuote", "OrderedList",
  "BulletList", "DefinitionList", "Header", "HorizontalRule", "Table", "Figure", "Div",
]);
const INLINE_TYPES = new Set([
  "Str", "Emph", "Underline", "Strong", "Strikeout", "Superscript", "Subscript",
  "SmallCaps", "Quoted", "Cite", "Code", "Space", "SoftBreak", "LineBreak", "Math",
  "RawInline", "Link", "Image", "Note", "Span",
]);
const DOC_BUSY_MSG = "Document is busy (active operation or walk in progress)";

const NATIVE_CODES = Object.freeze({
  InvalidArg: ResultCode.INVALID_ARG,
  StringExpected: ResultCode.UTF8,
  Cancelled: ResultCode.CANCELLED,
  GenericFailure: ResultCode.CONVERT,
});

function callNative(run) {
  try {
    return run();
  } catch (error) {
    const code = NATIVE_CODES[error?.code];
    throw code === undefined ? error : new WeavonError(error.message, code);
  }
}

/** Returns binary data as a `Uint8Array`, which the addon accepts. */
function nativeInput(input) {
  if (input instanceof ArrayBuffer) {
    return new Uint8Array(input);
  }
  if (ArrayBuffer.isView(input) && !(input instanceof Uint8Array)) {
    return new Uint8Array(input.buffer, input.byteOffset, input.byteLength);
  }
  return input;
}

function nativeOptions(options) {
  const media = options?.media;
  if (!media || typeof media !== "object") {
    return options;
  }
  if (Array.isArray(media) || ArrayBuffer.isView(media) || media instanceof ArrayBuffer) {
    throw new WeavonError("the media option must be an object that maps paths to files.", ResultCode.INVALID_ARG);
  }
  const files = Object.entries(media).map(([path, file]) => [
    path,
    typeof file === "string" ? Buffer.from(file, "base64") : nativeInput(file),
  ]);
  return { ...options, media: Object.fromEntries(files) };
}

/** Stops a cancelled call and reports the stage of a call on the module. */
function enterStage(options, stage) {
  if (options?.cancelToken?.isCancelled) {
    throw new WeavonError("The conversion was cancelled.", ResultCode.CANCELLED);
  }
  try {
    options?.progress?.({ stage, fileIndex: undefined, fileTotal: undefined, message: undefined });
  } catch (error) {
    throw new WeavonError(`progress callback failed: ${error?.message ?? error}`, ResultCode.CONVERT, { cause: error });
  }
}

function metaValueToPlain(value) {
  switch (value?.t) {
    case "MetaMap":
      return Object.fromEntries(Object.entries(value.c).map(([k, v]) => [k, metaValueToPlain(v)]));
    case "MetaList":
      return value.c.map(metaValueToPlain);
    case "MetaBool":
      return Boolean(value.c);
    case "MetaString":
      return String(value.c);
    default:
      return stringify(value);
  }
}

function walkJson(astDoc, callbacks) {
  if (callbacks === null || typeof callbacks !== "object" || Array.isArray(callbacks)) {
    throw new WeavonError("walk callbacks must be an object.", ResultCode.INVALID_ARG);
  }
  const blockCbs = new Map();
  const inlineCbs = new Map();
  let anyBlock = null;
  let anyInline = null;

  for (const [key, fn] of Object.entries(callbacks)) {
    if (fn === undefined || fn === null) continue;
    if (typeof fn !== "function") {
      throw new WeavonError(`callback for '${key}' must be a function.`, ResultCode.INVALID_ARG);
    }
    if (key === "Block" || key === "block") {
      anyBlock = fn;
    } else if (key === "Inline" || key === "inline") {
      anyInline = fn;
    } else if (BLOCK_TYPES.has(key)) {
      blockCbs.set(key, fn);
    } else if (INLINE_TYPES.has(key)) {
      inlineCbs.set(key, fn);
    } else {
      throw new WeavonError(`unknown AST node type '${key}' in walk callbacks.`, ResultCode.INVALID_ARG);
    }
  }

  if (blockCbs.size === 0 && inlineCbs.size === 0 && !anyBlock && !anyInline) {
    return astDoc;
  }

  const normalizeResult = (res, kindSet, label) => {
    if (res === undefined || res === null) return undefined;
    if (Array.isArray(res)) {
      for (const item of res) {
        if (!item || typeof item !== "object" || !kindSet.has(item.t)) {
          throw new WeavonError(`expected ${label} node in returned array.`, ResultCode.INVALID_ARG);
        }
      }
      return res;
    }
    if (typeof res === "object" && kindSet.has(res.t)) {
      return res;
    }
    throw new WeavonError(`expected ${label} node or array from callback.`, ResultCode.INVALID_ARG);
  };

  return walk(astDoc, {
    block:
      blockCbs.size > 0 || anyBlock
        ? (node) => {
            const cb = blockCbs.get(node.t) ?? anyBlock;
            if (!cb) return undefined;
            return normalizeResult(cb(node), BLOCK_TYPES, "Block");
          }
        : undefined,
    inline:
      inlineCbs.size > 0 || anyInline
        ? (node) => {
            const cb = inlineCbs.get(node.t) ?? anyInline;
            if (!cb) return undefined;
            return normalizeResult(cb(node), INLINE_TYPES, "Inline");
          }
        : undefined,
  });
}

/**
 * In-memory Weavon document. On the native backend, holds the Rust `Pandoc` AST
 * directly (`Arc<Mutex<Option<Pandoc>>>`) with zero-copy selective-conversion `walk()`.
 */
export class Document {
  #native;
  #ast;
  #busy = false;

  constructor(nativeDoc, astDoc) {
    this.#native = nativeDoc;
    this.#ast = astDoc;
  }

  #assertNotBusy() {
    if (this.#busy) {
      throw new WeavonError(DOC_BUSY_MSG, ResultCode.CONVERT);
    }
  }

  /** Parses text or binary input into a managed `Document`. */
  static parse(input, options) {
    if (addon !== null) {
      const inner = callNative(() =>
        addon.Document.parse(nativeInput(input), nativeOptions(options)),
      );
      return new Document(inner, null);
    }
    enterStage(options, "read");
    const { progress, ...request } = options ?? {};
    return new Document(null, JSON.parse(getDefaultCore().convert({ ...request, input, to: "json" })));
  }

  /** Runs a method of the core on the JSON tree. */
  #run(method, stage, options, tree = this.#ast) {
    this.#assertNotBusy();
    enterStage(options, stage);
    const { progress, ...request } = options;
    return getDefaultCore()[method]({ ...request, input: JSON.stringify(tree), from: "json" });
  }

  /** Renders this document to `to` format (`string` for text, `Buffer` for binary). */
  toFormat(to, options) {
    if (this.#native !== null) {
      return callNative(() => this.#native.toFormat(to, nativeOptions(options)));
    }
    return textOrBuffer(this.#run("convertBytes", "write", { ...options, to }), to);
  }

  /** Renders this document to PDF bytes using the embedded PDF engine. */
  toPdf(options) {
    if (this.#native !== null) {
      return callNative(() => this.#native.toPdf(nativeOptions(options)));
    }
    this.#assertNotBusy();
    const { preset, standard, css, ...request } = options ?? {};
    enterStage(request, "layout");
    const text = (value) => ({ t: "MetaString", c: String(value) });
    const meta = {
      "pdf-preset": preset === undefined ? undefined : text(preset),
      "pdf-standard": Array.isArray(standard) ? { t: "MetaList", c: standard.map(text) } : standard && text(standard),
      "pdf-css": css === undefined ? undefined : text(css),
    };
    const tree = { ...this.#ast, meta: { ...this.#ast.meta, ...meta } };
    return toBuffer(this.#run("convertBytes", "write", { ...request, to: "pdf" }, tree));
  }

  /** Serializes this document to Pandoc JSON text. */
  toJson() {
    if (this.#native !== null) {
      return callNative(() => this.#native.toJson());
    }
    this.#assertNotBusy();
    return JSON.stringify(this.#ast);
  }

  /** Returns the number of top-level blocks in this document. */
  blockCount() {
    if (this.#native !== null) {
      return callNative(() => this.#native.blockCount());
    }
    this.#assertNotBusy();
    return this.#ast.blocks.length;
  }

  /** Returns document metadata as a plain JS object. */
  meta() {
    if (this.#native !== null) {
      return callNative(() => this.#native.meta());
    }
    this.#assertNotBusy();
    return Object.fromEntries(
      Object.entries(this.#ast.meta ?? {}).map(([k, v]) => [k, metaValueToPlain(v)]),
    );
  }

  /**
   * Walks the document in-process, converting ONLY AST nodes whose type name
   * appears in `callbacks`, and applies returned edits atomically.
   */
  walk(callbacks) {
    if (this.#native !== null) {
      callNative(() => this.#native.walk(callbacks));
      return this;
    }
    this.#assertNotBusy();
    this.#busy = true;
    try {
      this.#ast = walkJson(this.#ast, callbacks);
    } finally {
      this.#busy = false;
    }
    return this;
  }

  /** Splits this document into RAG chunks. */
  chunks(options) {
    if (this.#native !== null) {
      return callNative(() => this.#native.chunks(options));
    }
    const { overlap = 0, ...request } = options ?? {};
    return this.#run("chunk", "read", { ...request, overlapTokens: request.overlapTokens ?? overlap });
  }

  /** Lints this document and returns findings (or SARIF/human output). */
  lint(options) {
    if (this.#native !== null) {
      return callNative(() => this.#native.lint(options));
    }
    return this.#run("lint", "read", options ?? {});
  }
}
