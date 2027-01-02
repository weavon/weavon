// Type declarations for the Weavon Node.js package (`index.mjs`).

import type {
  AsyncMethods as CoreAsyncMethods,
  BinaryInput,
  BinaryOutputFormat,
  CallOptions,
  CheckResult,
  ChunkOptions,
  ConvertOptions as CoreConvertOptions,
  ConvertWithLogResult,
  DiffOptions,
  DocumentOptions,
  EditOptions,
  EditResult,
  ExtractOptions,
  ExtractResult,
  Filter as CoreFilter,
  FilterDocument,
  FilterFunction as CoreFilterFunction,
  FormatNames,
  FormatsOptions,
  HtmlMathMethod,
  InspectResult,
  LintFinding,
  LintOptions,
  ProgressEvent,
  WeavonChunk,
  WeavonVersion,
  WasmSource,
} from "./core.js";
import type { Block, Document as AstDoc, Inline, PandocDocument, VisitResult, WalkVisitors } from "./ast.js";

export {
  MAX_INPUT_BYTES,
  MAX_REQUEST_BYTES,
  ResultCode,
  WeavonError,
  createWeavonOnDemand,
  createWeavonWorker,
  serveWorker,
} from "./core.js";
export type {
  BinaryInput,
  BinaryOutputFormat,
  BlockAddress,
  CallOptions,
  CaptionPosition,
  CheckFinding,
  CheckResult,
  ChunkOptions,
  CiteMethod,
  ConversionDiagnostic,
  ConvertWithLogResult,
  DiagnosticLocation,
  DiffOptions,
  DocumentOptions,
  EditChange,
  EditOptions,
  EditResult,
  EmailObfuscation,
  ExtractOptions,
  ExtractResult,
  FetchedBody,
  FilterDocument,
  FormatNames,
  FormatsOptions,
  HighlightStyle,
  HtmlMathMethod,
  InspectResult,
  OutlineEntry,
  Revision,
  LintFinding,
  LintLocation,
  LintOptions,
  LogEntry,
  LogSourcePos,
  LogVerbosity,
  ProgressEvent,
  ReceiptRevision,
  ReferenceLocation,
  TopLevelDivision,
  TrackChanges,
  WeavonChunk,
  WeavonVersion,
  WeavonOnDemand,
  WeavonWorker,
  WrapMode,
  ResultCodeValue,
  WasmSource,
} from "./core.js";
export type FilterFunction<TDocument extends FilterDocument = PandocDocument> = CoreFilterFunction<TDocument>;
export type Filter<TDocument extends FilterDocument = PandocDocument> = CoreFilter<TDocument>;
export type ConvertOptions<TDocument extends FilterDocument = PandocDocument> = CoreConvertOptions<TDocument>;
export type AsyncMethods<TDocument extends FilterDocument = PandocDocument> = CoreAsyncMethods<TDocument>;
export type {
  Alignment,
  AstDocument,
  Attr,
  Block,
  Caption,
  Cell,
  Citation,
  CitationMode,
  ColSpec,
  ColWidth,
  Format,
  Inline,
  ListAttributes,
  ListNumberDelim,
  ListNumberStyle,
  MathType,
  MetaValue,
  PandocDocument,
  QuoteType,
  Row,
  TableBody,
  TableFoot,
  TableHead,
  Target,
  VisitResult,
  WalkVisitors,
} from "./ast.js";
export {
  MAX_WALK_DEPTH,
  PANDOC_API_VERSION,
  attr,
  blockQuote,
  bulletList,
  code,
  codeBlock,
  definitionList,
  div,
  doc,
  emph,
  figure,
  header,
  horizontalRule,
  image,
  lineBreak,
  link,
  math,
  metaBlocks,
  metaBool,
  metaInlines,
  metaList,
  metaMap,
  metaString,
  note,
  orderedList,
  para,
  plain,
  quoted,
  rawBlock,
  rawInline,
  smallCaps,
  softBreak,
  space,
  span,
  str,
  strikeout,
  stringify,
  strong,
  subscript,
  superscript,
  table,
  underline,
  walk,
} from "./ast.js";

/** The backend of the calls: the Node-API addon or the WebAssembly module. */
export type BackendKind = "native" | "wasm";

/** Returns `"native"` when the calls run in the Node-API addon, or `"wasm"`. */
export declare function backend(): BackendKind;

/** Stops the calls that get it as `cancelToken`. */
export declare class CancelToken {
  constructor();
  cancel(): void;
  readonly isCancelled: boolean;
}

/** The options of a call that is not asynchronous, which has no `timeoutMs`. */
export type Sync<T> = Omit<T, "timeoutMs">;

/** Selective-conversion AST callbacks keyed by Pandoc node type name. */
export type SelectiveWalkCallbacks = {
  [K in Block["t"]]?: (node: Extract<Block, { t: K }>) => VisitResult<Block>;
} & {
  [K in Inline["t"]]?: (node: Extract<Inline, { t: K }>) => VisitResult<Inline>;
} & {
  Block?: (node: Block) => VisitResult<Block>;
  Inline?: (node: Inline) => VisitResult<Inline>;
  block?: (node: Block) => VisitResult<Block>;
  inline?: (node: Inline) => VisitResult<Inline>;
};

export type NativeParseOptions = ParseOptions;

export interface ToFormatOptions {
  compat?: "native" | "pandoc" | "pandoc-3.15" | "pandoc-3.14" | "pandoc-3.13";
  standalone?: boolean;
  math?: HtmlMathMethod;
  sourceDateEpoch?: number;
  media?: Record<string, string | BinaryInput>;
  cancelToken?: CancelToken;
  progress?: (event: ProgressEvent) => void;
}

export interface ToPdfOptions {
  preset?: "article" | "report" | "book" | "letter" | "resume" | "slides";
  standard?: string | string[];
  css?: string;
  sourceDateEpoch?: number;
  media?: Record<string, string | BinaryInput>;
  cancelToken?: CancelToken;
  progress?: (event: ProgressEvent) => void;
}

export interface DocChunkOptions {
  maxTokens?: number;
  overlap?: number;
  overlapTokens?: number;
  clean?: boolean;
  cancelToken?: CancelToken;
  progress?: (event: ProgressEvent) => void;
}

export interface DocLintOptions {
  format?: "json" | "sarif" | "human";
  cancelToken?: CancelToken;
  progress?: (event: ProgressEvent) => void;
}

/** The options of `convertAsync`, without the input. */
export type NativeConvertOptions = Omit<ConvertOptions, "input" | "inputBase64">;

type BinaryFormatSpec = BinaryOutputFormat | `${BinaryOutputFormat}${"+" | "-"}${string}`;
type ConvertOutput<T extends string> = string extends T
  ? string | Buffer
  : Exclude<Lowercase<T>, BinaryFormatSpec> extends never
    ? Buffer
    : Extract<Lowercase<T>, BinaryFormatSpec> extends never
      ? string
      : string | Buffer;

type BinaryDiffFormat = "pdf" | "docx";
type DiffFormat = DiffOptions["to"];
type DiffOutput<T extends DiffFormat> = Exclude<T, BinaryDiffFormat> extends never
  ? Uint8Array
  : Extract<T, BinaryDiffFormat> extends never
    ? string
    : string | Uint8Array;

/**
 * In-memory managed Weavon document returned by `Document.parse(...)`.
 *
 * On the native backend this holds the Rust `Pandoc` AST directly (`Arc<Mutex<Option<Pandoc>>>`)
 * with zero-copy selective-conversion `walk()`. On the WASM fallback it wraps the AST transparently.
 */
export interface NativeDocument {
  toFormat<T extends string>(to: T, options?: ToFormatOptions): ConvertOutput<T>;
  toPdf(options?: ToPdfOptions): Buffer;
  toJson(): string;
  blockCount(): number;
  meta(): Record<string, unknown>;
  walk(callbacks: SelectiveWalkCallbacks): this;
  chunks(options?: DocChunkOptions): WeavonChunk[];
  lint<F extends LintFormat = "json">(options?: DocLintOptions & { format?: F }): LintOutput<F>;
}

/** Alias for `NativeDocument`. */
export type WeavonDocument = NativeDocument;

/** Runtime constructor/namespace for managed Weavon documents (`Document.parse(...)`). */
export interface NativeDocumentConstructor {
  readonly prototype: NativeDocument;
  new (internal: never): NativeDocument;
  parse(input: string | BinaryInput, options?: NativeParseOptions): NativeDocument;
}

/**
 * Runtime value for managed in-memory documents (`Document.parse(...)` and `x instanceof Document`).
 *
 * In TypeScript type position, `Document` preserves backward compatibility as the plain Pandoc
 * JSON AST interface (`AstDocument`); use `NativeDocument` / `WeavonDocument` to annotate
 * instances returned by `Document.parse(...)`.
 */
export interface Document extends AstDoc {}
export declare const Document: NativeDocumentConstructor;

export declare function version(): WeavonVersion;
/** Returns the format names that `from` and `to` accept. */
export declare function formats(options?: Sync<FormatsOptions>): FormatNames;

/** Converts a document. A text format gives a string, and a binary format gives a `Buffer`. */
export declare function convert<const T extends string>(
  input: string | BinaryInput,
  options: Omit<Sync<NativeConvertOptions>, "to"> & { to: T },
): ConvertOutput<T>;
export declare function convert<const T extends string>(
  options: Omit<Sync<ConvertOptions>, "to"> & { to: T },
): ConvertOutput<T>;

/**
 * Converts a document without blocking the JavaScript thread, and its
 * callbacks can return promises. `cancelToken`, `signal` and `timeoutMs` stop
 * the call at once, with `ResultCode.CANCELLED` or `ResultCode.TIMEOUT`.
 *
 * The Node-API addon uses its own threads. In Node.js, the WebAssembly module
 * uses a worker thread when the call has one of the three stop options, and
 * else it runs on the calling thread.
 */
export declare function convertAsync<const T extends string>(
  input: string | BinaryInput,
  options: Omit<NativeConvertOptions, "to"> & { to: T },
): Promise<ConvertOutput<T>>;
export declare function convertAsync<const T extends string>(
  options: Omit<ConvertOptions, "to"> & { to: T },
): Promise<ConvertOutput<T>>;

/** Converts a document and returns `{ output, log, diagnostics }`. */
export declare function convertWithLog<const T extends string>(
  input: string | BinaryInput,
  options: Omit<Sync<NativeConvertOptions>, "to"> & { to: T },
): ConvertWithLogResult<ConvertOutput<T>>;
export declare function convertWithLog<const T extends string>(
  options: Omit<Sync<ConvertOptions>, "to"> & { to: T },
): ConvertWithLogResult<ConvertOutput<T>>;
export declare function convertWithLogAsync<const T extends string>(
  input: string | BinaryInput,
  options: Omit<NativeConvertOptions, "to"> & { to: T },
): Promise<ConvertWithLogResult<ConvertOutput<T>>>;
export declare function convertWithLogAsync<const T extends string>(
  options: Omit<ConvertOptions, "to"> & { to: T },
): Promise<ConvertWithLogResult<ConvertOutput<T>>>;

/** The options that stop an async call. */
export type StopOptions = Pick<CallOptions, "cancelToken" | "signal" | "timeoutMs">;

/** The options of `diffAsync`, without the documents. */
export type DiffCallOptions = Omit<DiffOptions, "old" | "new">;

/** Compares two documents. A PDF or DOCX diff gives bytes, other formats give text. */
export declare function diff<T extends DiffFormat = "criticmarkup">(
  oldInput: string | BinaryInput,
  newInput: string | BinaryInput,
  options?: Omit<Sync<DiffCallOptions>, "to"> & { to?: T },
): DiffOutput<T>;
export declare function diff<T extends DiffFormat = "criticmarkup">(
  options: Omit<Sync<DiffOptions>, "to"> & { to?: T },
): DiffOutput<T>;
export declare function diffAsync<T extends DiffFormat = "criticmarkup">(
  oldInput: string | BinaryInput,
  newInput: string | BinaryInput,
  options?: Omit<DiffCallOptions, "to"> & { to?: T },
): Promise<DiffOutput<T>>;
export declare function diffAsync<T extends DiffFormat = "criticmarkup">(
  options: Omit<DiffOptions, "to"> & { to?: T },
): Promise<DiffOutput<T>>;

/** The options of `chunkAsync`, without the input. `overlap` is a short name of `overlapTokens`. */
export type ChunkCallOptions = Omit<ChunkOptions, "input" | "inputBase64"> & { overlap?: number };

/** Splits a document into chunks for retrieval. */
export declare function chunk(input: string | BinaryInput, options?: Sync<ChunkCallOptions>): WeavonChunk[];
export declare function chunk(options: Sync<ChunkOptions & { overlap?: number }>): WeavonChunk[];
export declare function chunkAsync(input: string | BinaryInput, options?: ChunkCallOptions): Promise<WeavonChunk[]>;
export declare function chunkAsync(options: ChunkOptions & { overlap?: number }): Promise<WeavonChunk[]>;

type LintFormat = LintOptions["format"];
type LintOutput<F extends LintFormat> =
  F extends "human" ? string : F extends "sarif" ? Record<string, unknown> : LintFinding[];
/** The result of `lint`, which depends on `format`. */
export type LintResult = LintOutput<LintFormat>;
/** The options of `lintAsync`, without the input. */
export type LintCallOptions = Omit<LintOptions, "input" | "inputBase64">;

/** Checks a document and returns its findings, or a SARIF object, or text for people. */
export declare function lint<F extends LintFormat = "json">(
  input: string | BinaryInput, options?: Sync<LintCallOptions> & { format?: F },
): LintOutput<F>;
export declare function lint<F extends LintFormat = "json">(options: Sync<LintOptions> & { format?: F }): LintOutput<F>;
export declare function lintAsync<F extends LintFormat = "json">(
  input: string | BinaryInput, options?: LintCallOptions & { format?: F },
): Promise<LintOutput<F>>;
export declare function lintAsync<F extends LintFormat = "json">(
  options: LintOptions & { format?: F },
): Promise<LintOutput<F>>;

/** The options of `inspectAsync` and `checkAsync`, without the input. */
export type DocumentCallOptions = Omit<DocumentOptions, "input" | "inputBase64">;
/** The options of `extractAsync`, without the input. */
export type ExtractCallOptions = Omit<ExtractOptions, "input" | "inputBase64">;

/**
 * Returns the format, the metadata keys, the outline and the address of each
 * top-level block, for example `notes.md#b2`, `report.pdf#p14/b3` or
 * `book.xlsx#Summary/A1:C4`. A heading with a number that no other heading
 * has also has `section`, for example `notes.md#h4.2`. `source` sets SOURCE,
 * and its default is `-`.
 */
export declare function inspect(input: string | BinaryInput, options?: Sync<DocumentCallOptions>): InspectResult;
export declare function inspect(options: Sync<DocumentOptions>): InspectResult;
export declare function inspectAsync(input: string | BinaryInput, options?: DocumentCallOptions): Promise<InspectResult>;
export declare function inspectAsync(options: DocumentOptions): Promise<InspectResult>;

/** Returns the text of the document, or of the part at `address`, with at most `tokens` tokens. */
export declare function extract(input: string | BinaryInput, options?: Sync<ExtractCallOptions>): ExtractResult;
export declare function extract(options: Sync<ExtractOptions>): ExtractResult;
export declare function extractAsync(input: string | BinaryInput, options?: ExtractCallOptions): Promise<ExtractResult>;
export declare function extractAsync(options: ExtractOptions): Promise<ExtractResult>;

/** Checks a document and returns each finding with the address of its block. */
export declare function check(input: string | BinaryInput, options?: Sync<DocumentCallOptions>): CheckResult;
export declare function check(options: Sync<DocumentOptions>): CheckResult;
export declare function checkAsync(input: string | BinaryInput, options?: DocumentCallOptions): Promise<CheckResult>;
export declare function checkAsync(options: DocumentOptions): Promise<CheckResult>;

/** The options of `editAsync`, without the input. */
export type EditCallOptions = Omit<EditOptions, "input" | "inputBase64">;

/** Replaces the text `old` with `new` in a text document or a DOCX file. */
export declare function edit(input: string | BinaryInput, options: Sync<EditCallOptions>): EditResult<string | Buffer>;
export declare function edit(options: Sync<EditOptions>): EditResult<string | Buffer>;
export declare function editAsync(input: string | BinaryInput, options: EditCallOptions): Promise<EditResult<string | Buffer>>;
export declare function editAsync(options: EditOptions): Promise<EditResult<string | Buffer>>;

// The client.

/** The options of `parse`. They are the convert options without the input and `to`. */
export type ParseOptions = Omit<ConvertOptions, "input" | "inputBase64" | "to">;
/** The options of `render`. They are the convert options without the input fields. */
export type RenderOptions = Omit<ConvertOptions, "input" | "inputBase64" | "from">;
/**
 * The options of `transform`. The reader options, for example `from` and
 * `mainContent`, go to `parse`. Both steps receive files, media, callbacks
 * and compatibility settings. `maxInputBytes` limits the source and its files.
 * Rendering the generated JSON uses at least the default input limit.
 */
export interface TransformOptions extends RenderOptions {
  /** The input format. The default finds it from the input. */
  from?: string;
  /** The visitors, or an array of visitors that run in order. */
  filter?: WalkVisitors | WalkVisitors[];
}

/**
 * The operations on one backend. Each method runs in the process, with no
 * subprocess, and throws a `WeavonError` on failure. It reads files and uses
 * the network only through the callbacks of its options.
 */
export declare class WeavonClient {
  private constructor();
  version(): WeavonVersion;
  sniffFormat(input: string | BinaryInput): string | null;
  /** Returns the format names that `from` and `to` accept. */
  formats(options?: Sync<FormatsOptions>): FormatNames;
  convert(options: Sync<ConvertOptions>): string;
  convertBytes(options: Sync<ConvertOptions>): Uint8Array;
  convertWithLog(options: Sync<ConvertOptions & { to: BinaryOutputFormat }>): ConvertWithLogResult<Uint8Array>;
  convertWithLog(options: Sync<ConvertOptions>): ConvertWithLogResult<string | Uint8Array>;
  convertBytesWithLog(options: Sync<ConvertOptions>): ConvertWithLogResult<Uint8Array>;
  diff(options: Sync<DiffOptions & { to: "pdf" | "docx" }>): Uint8Array;
  diff(options: Sync<DiffOptions>): string;
  chunk(options: Sync<ChunkOptions>): WeavonChunk[];
  lint<F extends LintFormat = "json">(options: Sync<LintOptions> & { format?: F }): LintOutput<F>;
  lintAsync<F extends LintFormat = "json">(options: LintOptions & { format?: F }): Promise<LintOutput<F>>;
  /** Returns the format, the outline and the address of each top-level block. */
  inspect(options: Sync<DocumentOptions>): InspectResult;
  /** Returns the text of the document, or of the part at `address`. */
  extract(options: Sync<ExtractOptions>): ExtractResult;
  /** Does the same as `extract`. The program and the MCP server use this name. */
  read(options: Sync<ExtractOptions>): ExtractResult;
  /** Checks a document and returns each finding with the address of its block. */
  check(options: Sync<DocumentOptions>): CheckResult;
  /** Replaces the text `old` with `new` in a text document or a DOCX file. */
  edit(options: Sync<EditOptions>): EditResult;
  /** Reads a document into the Pandoc JSON AST. */
  parse(input: string | BinaryInput, options?: ParseOptions): AstDoc;
  /** Writes a document and returns the output text. */
  render(doc: AstDoc, options: RenderOptions): string;
  /** Writes a document and returns the output bytes, for example PDF. */
  renderBytes(doc: AstDoc, options: RenderOptions): Uint8Array;
  /** Reads a document, applies the filter and writes the result. */
  transform(input: string | BinaryInput, options: TransformOptions): string;
}
export interface WeavonClient extends Omit<AsyncMethods, "lintAsync"> {}

/** Loads the module from bytes, a `WebAssembly.Module` or a `Response`. */
export declare function createWeavon(source: WasmSource): Promise<WeavonClient>;
/** Loads the module from a path, a `file:` URL, any `createWeavon` source, or `WEAVON_WASM_PATH`. */
export declare function loadWeavon(source?: string | URL | PromiseLike<string | URL> | WasmSource): Promise<WeavonClient>;
