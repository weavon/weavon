// Type declarations for `weavon.mjs`.

/** The result codes of the module. */
export declare const ResultCode: Readonly<{
  OK: 0;
  INVALID_ARG: 1;
  CONVERT: 2;
  PANIC: 3;
  UTF8: 4;
  CANCELLED: 5;
  TIMEOUT: 6;
}>;

/** One of the `ResultCode` values. */
export type ResultCodeValue = (typeof ResultCode)[keyof typeof ResultCode];

/** The default WebAssembly input and media limit in bytes (16 MiB). */
export declare const MAX_INPUT_BYTES: number;

/** The default JSON request limit in bytes (32 MiB). */
export declare const MAX_REQUEST_BYTES: number;

/** An error of the module. */
export declare class WeavonError extends Error {
  readonly name: "WeavonError";
  /** One of the `ResultCode` values. */
  readonly code: ResultCodeValue;
  constructor(message: string, code: ResultCodeValue, options?: ErrorOptions);
}

/** A token that stops the calls that get it as `cancelToken`. */
export declare class CancelToken {
  /** Stops the calls. */
  cancel(): void;
  readonly isCancelled: boolean;
}

/** Binary data: the bytes of a `.docx` file, an image or another file. */
export type BinaryInput = ArrayBuffer | ArrayBufferView;

/** The sources that `createWeavon` accepts. */
export type WasmSource =
  | BinaryInput
  | WebAssembly.Module
  | Response
  | PromiseLike<BinaryInput | WebAssembly.Module | Response>;

/** One event of `progress`, at the start of a stage. */
export interface ProgressEvent {
  /** For example `read`, `include`, `filter`, `citeproc`, `layout` or `write`. */
  stage: string;
  fileIndex: number | undefined;
  fileTotal: number | undefined;
  /** More detail, for example a filter name. */
  message: string | undefined;
}

/** The body and the media type of a remote file. */
export interface FetchedBody {
  body: string | BinaryInput;
  contentType?: string;
}

/** The options that stop a call or watch it. */
export interface CallOptions {
  /** Gets an event at the start of each stage. An error in it stops the call. */
  progress?: (event: ProgressEvent) => void;
  /** Stops the call with the code `CANCELLED`. */
  cancelToken?: Pick<CancelToken, "isCancelled">;
  /** Stops the call. A synchronous call sees only an abort from before its start or from a callback. */
  signal?: AbortSignal;
  /**
   * Stops the call with the code `TIMEOUT` after this number of milliseconds.
   * A synchronous WebAssembly call looks at the time while it allocates memory,
   * so it can pass the limit. A worker and the native addon stop at once.
   */
  timeoutMs?: number;
}

/**
 * The options that give files to a call. Without them, the call reads no file
 * and uses no network. A callback of a method whose name ends in Async can
 * return a promise.
 */
export interface HostOptions extends CallOptions {
  /**
   * Gives a local file that the document, a template or a citation names.
   * `null`, `undefined` and an `ENOENT` error mean that the file does not
   * exist. A file larger than `maxBytes` is an error.
   */
  readFile?: (path: string, limits: { maxBytes: number }) => MaybePromise<string | BinaryInput | null | undefined>;
  /** Gives the remote file at an `http` or `https` URL. */
  fetch?: (
    url: string,
    limits: { maxBytes: number },
  ) => MaybePromise<string | BinaryInput | FetchedBody | Response | null | undefined>;
}

/** A value, or a promise of it for a method whose name ends in Async. */
export type MaybePromise<T> = T | PromiseLike<T>;

/** A Pandoc JSON AST document shape accepted by filters. */
export interface FilterDocument {
  "pandoc-api-version": number[];
  meta: Record<string, unknown>;
  blocks: unknown[];
}

/**
 * Changes a document. `document` is the Pandoc JSON document. The function
 * changes it in place or returns a new one.
 */
export type FilterFunction<TDocument extends FilterDocument = FilterDocument> = (
  document: TDocument,
  scope: { index: number; to: string },
) => MaybePromise<object | null | undefined | void>;

/**
 * One filter: a function, the citation step, a WebAssembly module that reads
 * and writes Pandoc JSON, or the text of a Lua filter. Lua filters need the
 * native addon.
 */
export type Filter<TDocument extends FilterDocument = FilterDocument> =
  | FilterFunction<TDocument>
  | "citeproc"
  | { wasm: BinaryInput; name?: string }
  | { lua: string; name?: string };

/** The result of `formats`. */
export interface FormatNames {
  /** The names that `from` accepts. */
  input: string[];
  /** The names that `to` accepts. */
  output: string[];
}

/** The result of `WeavonWasm.version`. */
export interface WeavonVersion {
  /** The Weavon version. */
  version: string;
  /** The Pandoc version that compat mode matches. */
  pandoc_version: string;
  /** The Cargo features of the module. */
  features: Array<"markdown" | "html" | "pdf" | "latex" | "office" | "epub" | "academic" | "all-formats">;
}

/** The HTML math rendering method. `svg`/`mathsvg` require native mode. */
export type HtmlMathMethod =
  | "plain"
  | "mathml"
  | "mathjax"
  | `mathjax:${string}`
  | "katex"
  | `katex:${string}`
  | "webtex"
  | `webtex:${string}`
  | "gladtex"
  | "svg"
  | "mathsvg";

/** Text wrapping mode for writers. */
export type WrapMode = "auto" | "none" | "preserve";

/** E-mail obfuscation mode for HTML writers. */
export type EmailObfuscation = "none" | "references" | "javascript";

/** Top-level heading division type. */
export type TopLevelDivision = "default" | "section" | "chapter" | "part";

/** Placement of footnotes and reference links. */
export type ReferenceLocation = "block" | "section" | "document";

/** Handling of tracked changes in DOCX/ODT readers. */
export type TrackChanges = "accept" | "reject" | "all";

/** Citation output method for LaTeX/ConTeXt writers. */
export type CiteMethod = "citeproc" | "natbib" | "biblatex";

/** Caption placement for figures and tables. */
export type CaptionPosition = "above" | "below";

/** Built-in syntax highlighting modes and themes. */
export type HighlightStyle =
  | "breezedark"
  | "default"
  | "espresso"
  | "haddock"
  | "idiomatic"
  | "kate"
  | "monochrome"
  | "none"
  | "pygments"
  | "tango"
  | "zenburn";

/** Binary output format names. */
export type BinaryOutputFormat =
  | "pdf"
  | "docx"
  | "odt"
  | "ods"
  | "epub"
  | "epub2"
  | "epub3"
  | "pptx"
  | "xlsx"
  | "chunkedhtml";

/** Verbosity level of a Pandoc-compatible log entry. */
export type LogVerbosity = "ERROR" | "WARNING" | "INFO";

/** Source location inside a structured log entry (e.g. `UnclosedDiv`). */
export interface LogSourcePos {
  source: string;
  line: number;
  column: number;
}

/**
 * One Pandoc-compatible structured log entry (matching `weavon --log` /
 * `pandoc --log`).
 */
export interface LogEntry {
  /** The Pandoc log message type, e.g. `"DuplicateLinkReference"` or `"CouldNotConvertTeXMath"`. */
  type: string;
  /** The severity level: `"ERROR"`, `"WARNING"`, or `"INFO"`. */
  verbosity: LogVerbosity;
  /** The human-readable formatted message text. */
  pretty: string;
  /** Variant-specific detail message, when present. */
  message?: string;
  /**
   * Variant-specific content text, when present. For `InlineNotRendered` and
   * `BlockNotRendered`, the node in Pandoc JSON.
   */
  contents?: string | { t: string; c?: unknown };
  /** File or resource path, when present. */
  path?: string;
  /** Input source name, when present. */
  source?: string;
  /** 1-based line number, when present. */
  line?: number;
  /** 1-based column number, when present. */
  column?: number;
  /** Additional Pandoc log fields specific to the message type. */
  [key: string]: unknown;
}

/** Source location with one-based lines and character columns. */
export interface DiagnosticLocation {
  file: string;
  start_line: number;
  start_col: number;
  end_line: number;
  end_col: number;
}

/** A Weavon diagnostic recorded during conversion. */
export interface ConversionDiagnostic {
  code: string;
  severity: string;
  message: string;
  location: DiagnosticLocation | null;
  secondary: { location: DiagnosticLocation | null; label: string }[];
  help: string | null;
  suggestion: string | null;
  schema_version?: number;
  address?: string | null;
  fix?: string | { text: string; kind?: "edit" | "argument"; replace?: string; from?: string; to?: string } | null;
}

/** Result of `convertWithLog` / `convertBytesWithLog`. */
export interface ConvertWithLogResult<TOutput = string | Uint8Array> {
  /** The converted document (`string` for text formats, `Uint8Array` for binary formats). */
  output: TOutput;
  /** The Pandoc-compatible structured warning/info log entries recorded during conversion. */
  log: LogEntry[];
  /** Weavon diagnostics, including PDF glyph and shaping warnings. */
  diagnostics: ConversionDiagnostic[];
}

/** The options of `WeavonWasm.convert`, `convertBytes`, `convertWithLog`, and `convertBytesWithLog`. */
export interface ConvertOptions<TDocument extends FilterDocument = FilterDocument> extends HostOptions {
  /** Combined document and file budget in bytes for this call. WebAssembly defaults to 16 MiB and accepts up to 64 MiB. */
  maxInputBytes?: number;
  /** Output budget in bytes for this call. WebAssembly defaults to 32 MiB and accepts up to 64 MiB. */
  maxOutputBytes?: number;
  /**
   * The document: text, or bytes for a binary format such as PDF (or DOCX/EPUB
   * in a build with the `office` or `epub` feature).
   */
  input?: string | BinaryInput;
  /** The document bytes as base64 text. Give `input` or `inputBase64`, not both. */
  inputBase64?: string;
  /**
   * The input format, for example `markdown`, `html`, or `pdf` (other formats
   * such as `docx` require the corresponding Cargo feature or native addon).
   * With no format, native mode finds the format from the bytes and compat mode
   * uses `markdown`.
   */
  from?: string;
  /** The output format, for example `html`, `markdown`, `json` or `pdf`. */
  to: string;
  /** Writes a complete document with the default template. The default is `false`. */
  standalone?: boolean;
  /** Use `pandoc` for Pandoc 3.15 output. The default is `native`. */
  compat?: "native" | "pandoc" | "pandoc-3.15" | "pandoc-3.14" | "pandoc-3.13";
  /** Alias for `compat`. Give `compat` or `compatMode`, not both. */
  compatMode?: "native" | "pandoc" | "pandoc-3.15" | "pandoc-3.14" | "pandoc-3.13";
  /** The HTML math method. `svg`/`mathsvg` need native mode. The default is `mathml`. */
  math?: HtmlMathMethod;
  /** Alias for `math`. Give `math` or `htmlMathMethod`, not both. */
  htmlMathMethod?: HtmlMathMethod;
  /** The time for reproducible output, in seconds since 1970-01-01 00:00:00 UTC. */
  sourceDateEpoch?: number;
  /** The PDF engine. Only `embedded` exists, and it needs the `pdf` feature and native mode. */
  pdfEngine?: "embedded";
  /**
   * Files that the document refers to, by relative path, for example
   * `{ "img/logo.png": bytes }`. A string value is base64 text.
   */
  media?: Record<string, string | BinaryInput>;
  /** Keeps only the main article of HTML input. */
  mainContent?: boolean;
  /** Cleans the document for a language model. */
  clean?: boolean;
  /** The base URL for relative links and images. */
  baseUrl?: string;
  /** Include a table of contents. The default is `false`. */
  toc?: boolean;
  /** Alias for `toc`. Give `toc` or `tableOfContents`, not both. */
  tableOfContents?: boolean;
  /** Maximum heading depth shown in the generated table of contents (1 to 6). */
  tocDepth?: number;
  /** Prefix headings with hierarchical numbers (defaults to `false`, or `true` with `numberOffset`). */
  numberSections?: boolean;
  /** Initial numbering offsets for each heading depth. */
  numberOffset?: number[];
  /** Adjust every heading level up or down by this delta. */
  shiftHeadingLevelBy?: number;
  /** Line-wrapping policy (`auto`, `none`, or `preserve`). */
  wrap?: WrapMode;
  /** Target line width in characters for wrapped text and tables. */
  columns?: number;
  /** Tab expansion width in spaces (defaults to 4). */
  tabStop?: number;
  /** Omit raw HTML comments while reading (defaults to `false`). */
  stripComments?: boolean;
  /** Keep literal tab characters rather than expanding them to spaces (defaults to `false`). */
  preserveTabs?: boolean;
  /** Restrict writer output to ASCII characters where possible (defaults to `false`). */
  ascii?: boolean;
  /** Metadata key/value overrides (equivalent to Pandoc `-M`). */
  metadata?: Record<string, unknown>;
  /** Template variable key/value overrides (equivalent to Pandoc `-V` / `--variable-json`). */
  variables?: Record<string, unknown>;
  /** Syntax highlighting style or mode (`none`, `default`, `idiomatic`, or a built-in theme name). */
  highlightStyle?: HighlightStyle;
  /** Alias for `highlightStyle`. Give `highlightStyle` or `syntaxHighlighting`, not both. */
  syntaxHighlighting?: HighlightStyle;
  /** Emit LaTeX code blocks with the `listings` package (defaults to `false`). */
  listings?: boolean;
  /** Resolution in dots per inch used for image sizing (defaults to 96). */
  dpi?: number;
  /** Default extension for image paths without one in Pandoc Markdown or LaTeX. */
  defaultImageExtension?: string;
  /** Group HTML sections inside `<section>` containers (defaults to `false`). */
  sectionDivs?: boolean;
  /** HTML email address masking strategy (`none`, `references`, or `javascript`). */
  emailObfuscation?: EmailObfuscation;
  /** String prepended to generated anchor identifiers. */
  idPrefix?: string;
  /** Alias for `idPrefix`. Give `idPrefix` or `identifierPrefix`, not both. */
  identifierPrefix?: string;
  /** Leading text prepended to the HTML `<title>` tag; implies `standalone: true`. */
  titlePrefix?: string;
  /** LaTeX/DocBook container for top-level headings (`default`, `section`, `chapter`, or `part`). */
  topLevelDivision?: TopLevelDivision;
  /** Emit Markdown/reST links as reference definitions rather than inline URLs. */
  referenceLinks?: boolean;
  /** Where reference definitions and footnotes appear (`block`, `section`, or `document`). */
  referenceLocation?: ReferenceLocation;
  /** Render level 1 and 2 Markdown headings with underlines instead of `#`. */
  setextHeaders?: boolean;
  /** Emit HTML `<q>` tags for quoted inlines. */
  htmlQTags?: boolean;
  /** Reveal slide list items one by one. */
  incremental?: boolean;
  /** Heading depth that begins a new slide (0 to 6). */
  slideLevel?: number;
  /** Emit a figure index when supported by the output format. */
  listOfFigures?: boolean;
  /** Emit a table index when supported by the output format. */
  listOfTables?: boolean;
  /** Policy for DOCX/ODT tracked revisions (`accept`, `reject`, or `all`). */
  trackChanges?: TrackChanges;
  /** Default classes attached to indented Markdown code blocks. */
  indentedCodeClasses?: string[];
  /** LaTeX/ConTeXt citation output mode (`citeproc`, `natbib`, or `biblatex`). */
  citeMethod?: CiteMethod;
  /** Render reStructuredText tables with the `list-table` directive. */
  listTables?: boolean;
  /** Figure caption placement (`above` or `below`). */
  figureCaptionPosition?: CaptionPosition;
  /** Table caption placement (`above` or `below`). */
  tableCaptionPosition?: CaptionPosition;
  /** The text of a template. It implies `standalone: true`. */
  template?: string;
  /** The path of the template. Its folder and its extension give the paths of the partials. */
  templateName?: string;
  /** The bytes of a DOCX, ODT or PPTX file that gives the styles of the output. */
  referenceDoc?: BinaryInput;
  /**
   * Files that the conversion can read, by path, for example a bibliography, a
   * citation style or a partial. A string value is the text of the file.
   */
  files?: Record<string, string | BinaryInput>;
  /** The filters, in the order in which they run. */
  filters?: Filter<TDocument> | Filter<TDocument>[];
  /** Runs the citation step after `filters`. */
  citeproc?: boolean;
  /** The paths of the bibliography files. */
  bibliography?: string | string[];
  /** The path of the citation style. */
  csl?: string;
  /** The path of the file with the journal abbreviations. */
  citationAbbreviations?: string;
  /** Replaces each include directive with its file. */
  enableInclude?: boolean;
}

/** The options of `WeavonWasm.diff`. */
export interface DiffOptions extends CallOptions {
  /** The old document: text, or bytes for a binary format. */
  old: string | BinaryInput;
  /** The new document: text, or bytes for a binary format. */
  new: string | BinaryInput;
  /** The input format of the two documents. The default finds it from the bytes. */
  from?: string;
  /** The input format of the old document. */
  oldFormat?: string;
  /** The input format of the new document. */
  newFormat?: string;
  /**
   * The output format. The default is `criticmarkup`. `pdf` requires the `pdf`
   * feature; `docx` requires a build with the `office` feature or the native
   * N-API addon.
   */
  to?: "criticmarkup" | "html" | "html5" | "markdown" | "md" | "json" | "docx" | "pdf";
  /** The author of each change mark. */
  author?: string;
  /** The date of each change mark. */
  date?: string;
  /** The time for reproducible output, in seconds since 1970-01-01 00:00:00 UTC. */
  sourceDateEpoch?: number;
}

/** The options of `WeavonWasm.chunk`. */
export interface ChunkOptions extends CallOptions {
  /** The document: text, or bytes for a binary format. */
  input?: string | BinaryInput;
  /** The document bytes as base64 text. Give `input` or `inputBase64`, not both. */
  inputBase64?: string;
  /** The input format. The default finds it from `source` and the bytes. */
  from?: string;
  /** The file name of the input, for example `notes.docx`. */
  source?: string;
  /** The largest token estimate of a chunk. The default is 512. */
  maxTokens?: number;
  /** The tokens that a chunk repeats from the previous chunk. The default is 64. */
  overlapTokens?: number;
  /** Keeps only the main article of HTML input. */
  mainContent?: boolean;
  /** Cleans the document for a language model. */
  clean?: boolean;
}

/** One chunk of a document. */
export interface WeavonChunk {
  /** The position of the chunk, from 0. */
  index: number;
  /** The heading texts from the top level down to the section of the chunk. */
  heading_path: string[];
  /** The text of the chunk as clean Markdown. */
  markdown: string;
  /** The token estimate of `markdown`. */
  token_estimate: number;
  /** The number of characters of `markdown`. */
  char_count: number;
  /** The index of the first top-level block of the chunk. */
  block_start: number;
  /** The index after the last top-level block of the chunk. */
  block_end: number;
  /** The plain-text document metadata, for example `title`. */
  metadata: Record<string, string>;
}

/** The options of `WeavonWasm.lint`. */
export interface LintOptions extends CallOptions {
  /** The document: text, or bytes for a binary format. */
  input?: string | BinaryInput;
  /** The document bytes as base64 text. Give `input` or `inputBase64`, not both. */
  inputBase64?: string;
  /** The input format. The default finds it from the bytes. */
  from?: string;
  /** The output form. The default is `json`. */
  format?: "json" | "sarif" | "human";
}

/** A place in the document. Lines and columns start at 1. */
export interface LintLocation {
  file: string;
  start_line: number;
  start_col: number;
  end_line: number;
  end_col: number;
}

/** One finding of `WeavonWasm.lint` in the `json` format. */
export interface LintFinding {
  code: string;
  severity: "error" | "warning" | "info" | "hint";
  message: string;
  location: LintLocation | null;
  secondary: Array<{ location: LintLocation | null; label: string }>;
  help: string | null;
  suggestion: string | null;
  schema_version?: number;
  address?: string | null;
  fix?: string | { text: string; kind?: "edit" | "argument"; replace?: string; from?: string; to?: string } | null;
}

/** The options of `WeavonWasm.inspect` and `WeavonWasm.check`. */
export interface DocumentOptions extends CallOptions {
  /** The document: text, or bytes for a binary format. */
  input?: string | BinaryInput;
  /** The document bytes as base64 text. Give `input` or `inputBase64`, not both. */
  inputBase64?: string;
  /** The input format. The default finds it from `source` and the bytes. */
  from?: string;
  /** The source name of the addresses and the revision, for example `notes.md`. The default is `-`. */
  source?: string;
  /** Keeps only the main article of HTML input. */
  mainContent?: boolean;
  /** Cleans the document for a language model. */
  clean?: boolean;
}

/** The options of `WeavonWasm.extract`. */
export interface ExtractOptions extends DocumentOptions {
  /** An address, for example `b2`, `notes.md#h4.2`, `p14/b3` or `Summary/A1:C4`. The default is the whole document. */
  address?: string;
  /** The largest token estimate of the text. The default is 4000. */
  tokens?: number;
  /** Puts the text in an untrusted-content envelope. */
  envelope?: boolean;
}

/** The source, the SHA-256 of the input bytes and the analysis of a result. */
export interface Revision {
  source: string;
  source_sha256: string;
  analysis_id: string;
}

/**
 * The block address `SOURCE#bN`, where `N` counts the top-level blocks from 1.
 * A block of a PDF or PPTX document has `SOURCE#pN/bM`, its page or slide and
 * its number there. A sheet of an XLSX or ODS document has
 * `SOURCE#SHEET/CELL:CELL`, the range of its cells with text.
 */
export type BlockAddress = string;

/** One heading of the outline. */
export interface OutlineEntry {
  level: number;
  id: string;
  text: string;
  address?: BlockAddress;
  /** `SOURCE#hNUMBER`, the section of a heading with a number that no other heading has. */
  section?: string;
}

/** The result of `WeavonWasm.inspect`. */
export interface InspectResult {
  format: string;
  blocks: number;
  /** The metadata keys. */
  metadata: string[];
  outline: OutlineEntry[];
  revision: Revision;
  /** The kind and the address of each top-level block. */
  parts: Array<{ kind: string; address?: BlockAddress }>;
}

/** The result of `WeavonWasm.extract`. */
export interface ExtractResult {
  text: string;
  revision: Revision;
  /** The token estimate of `text`. */
  tokens: number;
  /** `true` when the token limit cut the text. */
  truncated: boolean;
  /** The address of the text, or the source name for the whole document. */
  address?: string;
  /** Warnings emitted when source text was cut while reading. */
  warnings?: Array<{ code: string; message: string }>;
}

/** One finding of `WeavonWasm.check`. Lines and columns start at 1. */
export interface CheckFinding {
  code: string;
  severity: "error" | "warning" | "info" | "hint";
  message: string;
  address?: BlockAddress;
  location?: { start_line: number; start_col: number; end_line: number; end_col: number };
  fix?: { text: string; kind?: "edit"; replace?: string };
}

/** The result of `WeavonWasm.check`. */
export interface CheckResult {
  findings: CheckFinding[];
  revision: Revision;
}

/** The options of `edit`. */
export interface EditOptions extends CallOptions {
  /** The document: text, or the bytes of a DOCX file. */
  input?: string | BinaryInput;
  /** The document bytes as base64 text. Give `input` or `inputBase64`, not both. */
  inputBase64?: string;
  /** The input format. The default finds it from the bytes. */
  from?: string;
  /** The source name of the addresses and the revisions. The default is `-`. */
  source?: string;
  /** The text to find. It must occur one time, or give `replaceAll`. */
  old: string;
  /** The text to write. */
  new: string;
  replaceAll?: boolean;
  /** The address of the block of a text document that has `old`. */
  address?: string;
  /** The SHA-256 of the document. A document with other bytes is an error. */
  expectSha256?: string;
  /** Makes the edit of a DOCX file a tracked change. `date` is an ISO 8601 time. */
  trackChanges?: { author: string; date: string };
}

/** A source with the SHA-256 of its bytes, in the receipt of `edit`. */
export interface ReceiptRevision {
  source_id: string;
  digest: string;
  analysis: { segmentation_version: string; fingerprint?: string };
}

/** One changed block of `edit`, with the SHA-256 of its text before and after. */
export interface EditChange {
  change: "replace" | "insert" | "remove";
  address: BlockAddress;
  before?: string;
  after?: string;
}

/** The result of `edit`. */
export interface EditResult<TOutput = string | Uint8Array> {
  /** The new document: text, or bytes for DOCX. */
  output: TOutput;
  receipt: {
    schema: "weavon.receipt";
    schema_version: string;
    /** The document before the edit. */
    base: ReceiptRevision;
    /** The document after the edit. */
    result: ReceiptRevision;
    changes: EditChange[];
    /** The blocks with a new address and the same text. */
    moves: Array<{ old: BlockAddress; new: BlockAddress }>;
  };
}

/** The methods whose name ends in Async. Each one takes the options of the method without Async. */
export interface AsyncMethods<TDocument extends FilterDocument = FilterDocument> {
  convertAsync(options: ConvertOptions<TDocument>): Promise<string>;
  convertBytesAsync(options: ConvertOptions<TDocument>): Promise<Uint8Array>;
  convertWithLogAsync(options: ConvertOptions<TDocument>): Promise<ConvertWithLogResult>;
  convertBytesWithLogAsync(options: ConvertOptions<TDocument>): Promise<ConvertWithLogResult<Uint8Array>>;
  diffAsync(options: DiffOptions & { to: "pdf" | "docx" }): Promise<Uint8Array>;
  diffAsync(options: DiffOptions): Promise<string>;
  chunkAsync(options: ChunkOptions): Promise<WeavonChunk[]>;
  lintAsync(options: LintOptions & { format: "human" }): Promise<string>;
  lintAsync(options: LintOptions & { format: "sarif" }): Promise<Record<string, unknown>>;
  lintAsync(options: LintOptions): Promise<LintFinding[]>;
  inspectAsync(options: DocumentOptions): Promise<InspectResult>;
  extractAsync(options: ExtractOptions): Promise<ExtractResult>;
  readAsync(options: ExtractOptions): Promise<ExtractResult>;
  checkAsync(options: DocumentOptions): Promise<CheckResult>;
  editAsync(options: EditOptions): Promise<EditResult>;
  formatsAsync(options?: FormatsOptions): Promise<FormatNames>;
}

/** The options of `formats`. */
export interface FormatsOptions extends CallOptions {
  /** The mode whose names the result has. The default is `native`. */
  compat?: "native" | "pandoc" | "pandoc-3.15" | "pandoc-3.14" | "pandoc-3.13";
}

/** Loads the module and returns a `WeavonWasm` instance. */
export declare function createWeavon(source: WasmSource): Promise<WeavonWasm>;

/**
 * Starts a compiled module in a synchronous call. The main thread of some
 * browsers refuses a large module here.
 */
export declare function createWeavonSync(module: WebAssembly.Module): WeavonWasm;

/**
 * Loads the module for worker threads. `spawn` returns a module worker whose
 * script calls `serveWorker(self)`. The default makes it from a `blob:` URL.
 */
export declare function createWeavonWorker(
  source: WasmSource,
  options?: { spawn?: () => unknown },
): Promise<WeavonWorker>;

/**
 * Returns a client that runs each call on `small`, and loads the complete
 * module on the first call that needs a format or citations that `small` does
 * not have.
 */
export declare function createWeavonOnDemand(
  small: WeavonWasm | WeavonWorker,
  loadComplete: () => Promise<WeavonWasm | WeavonWorker>,
): Promise<WeavonOnDemand>;

/** Runs the calls of a `WeavonWorker`. Call it in the script of the worker. */
export declare function serveWorker(port: unknown): void;

/**
 * One loaded Weavon module. Each method reads files and uses the network only
 * through the callbacks of its options, and throws a `WeavonError` on failure.
 * After an internal error, the next call starts a new instance of the module.
 */
export declare class WeavonWasm {
  private constructor();
  /** The compiled module, for example for `createWeavonWorker`. */
  readonly module: WebAssembly.Module | null;
  /** Returns the version, the Pandoc version and the Cargo features. */
  version(): WeavonVersion;
  /**
   * Returns the detected input format of the bytes, or `null` when no format
   * signature matches (plain text and Markdown return `null`; `convert` defaults
   * to `"markdown"`).
   */
  sniffFormat(input: string | BinaryInput): string | null;
  /** Returns the format names that `from` and `to` accept. */
  formats(options?: FormatsOptions): FormatNames;
  /** Converts a document and returns the output text. Use `convertBytes` for binary output. */
  convert(options: ConvertOptions): string;
  /** Converts a document and returns the output bytes. */
  convertBytes(options: ConvertOptions): Uint8Array;
  /** Converts a document to a binary format and returns `{ output, log, diagnostics }`. */
  convertWithLog(options: ConvertOptions & { to: BinaryOutputFormat }): ConvertWithLogResult<Uint8Array>;
  /**
   * Converts a document and returns `{ output, log, diagnostics }`. The output
   * is a string for text formats or a `Uint8Array` for binary formats.
   */
  convertWithLog(options: ConvertOptions): ConvertWithLogResult<string | Uint8Array>;
  /** Converts a document and returns `{ output, log, diagnostics }` with byte output. */
  convertBytesWithLog(options: ConvertOptions): ConvertWithLogResult<Uint8Array>;
  /** Compares two documents and returns the PDF or DOCX bytes. */
  diff(options: DiffOptions & { to: "pdf" | "docx" }): Uint8Array;
  /** Compares two documents and returns the output text. */
  diff(options: DiffOptions): string;
  /** Splits a document into chunks for retrieval. */
  chunk(options: ChunkOptions): WeavonChunk[];
  /** Checks a document and returns the report text. */
  lint(options: LintOptions & { format: "human" }): string;
  /** Checks a document and returns the SARIF 2.1.0 log. */
  lint(options: LintOptions & { format: "sarif" }): Record<string, unknown>;
  /** Checks a document and returns the findings. */
  lint(options: LintOptions): LintFinding[];
  /** Returns the format, the outline and the address of each top-level block. */
  inspect(options: DocumentOptions): InspectResult;
  /** Returns the text of the document, or of the part at `address`. */
  extract(options: ExtractOptions): ExtractResult;
  /** Does the same as `extract`. The program and the MCP server use this name. */
  read(options: ExtractOptions): ExtractResult;
  /** Checks a document and returns each finding with its block address. */
  check(options: DocumentOptions): CheckResult;
  /** Replaces the text `old` with `new` in a text document or a DOCX file. */
  edit(options: EditOptions): EditResult;
  /**
   * Starts a new instance of the module. Call it after an internal error on
   * the main thread of a browser that refuses a large module in a synchronous
   * call. The error message of the next call tells when this is necessary.
   */
  restart(): Promise<void>;
}
export interface WeavonWasm extends AsyncMethods {}

/**
 * The module in worker threads. A stop ends the thread, so it does not wait
 * for the module.
 */
export declare class WeavonWorker implements AsyncMethods {
  private constructor();
  /** Ends the idle threads. A later call starts a new one. */
  close(): Promise<void>;
}
export interface WeavonWorker extends AsyncMethods {}

/**
 * A small module, and a complete module that loads on the first call that
 * needs it. Make it with `createWeavonOnDemand`.
 */
export declare class WeavonOnDemand {
  private constructor();
  /** Loads the complete module before a call needs it. */
  load(): Promise<WeavonWasm | WeavonWorker>;
}
export interface WeavonOnDemand extends AsyncMethods {}
