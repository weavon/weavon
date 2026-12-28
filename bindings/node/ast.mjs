// The Pandoc AST builders and the in-process filter walker (ADR 29).
//
// A document is plain Pandoc JSON with the keys `pandoc-api-version`, `meta`
// and `blocks`. Each node is `{ t, c }`. The walker knows where each node type keeps
// its child blocks and inlines, so `walk` reaches every block and inline. A
// node type that the walker does not know keeps its content without a
// change.

import { WeavonError, ResultCode } from "./core.mjs";

/** The Pandoc API version of the documents that this module makes. */
export const PANDOC_API_VERSION = Object.freeze([1, 24]);

/**
 * The deepest JSON nesting, in arrays and objects, that `walk` and
 * `stringify` accept. A deeper value gives a `WeavonError` with
 * `ResultCode.INVALID_ARG`, not a JavaScript stack overflow. One node
 * takes 2 to 9 levels.
 */
export const MAX_WALK_DEPTH = 1024;

function tooDeep(name) {
  return new WeavonError(
    `${name} accepts values nested at most ${MAX_WALK_DEPTH} levels deep.`,
    ResultCode.INVALID_ARG,
  );
}

const INLINE_LIST_TYPES = new Set([
  "Emph", "Underline", "Strong", "Strikeout", "Superscript", "Subscript",
  "SmallCaps", "Para", "Plain", "MetaInlines",
]);
const BLOCK_LIST_TYPES = new Set(["BlockQuote", "Note", "MetaBlocks"]);

/**
 * Rebuilds the content `c` of a node of type `t` and applies the mappers to
 * each child list. This function is the one schema of the AST. Other values
 * stay the same objects. A type that it does not know keeps `c`.
 */
function mapContent(t, c, blocks, inlines, meta) {
  if (c === undefined) return c;
  if (INLINE_LIST_TYPES.has(t)) return inlines(c);
  if (BLOCK_LIST_TYPES.has(t)) return blocks(c);
  switch (t) {
    case "Quoted":
    case "Span":
      return [c[0], inlines(c[1])];
    case "Link":
    case "Image":
      return [c[0], inlines(c[1]), c[2]];
    case "Cite":
      return [
        c[0].map((citation) => ({
          ...citation,
          citationPrefix: inlines(citation.citationPrefix),
          citationSuffix: inlines(citation.citationSuffix),
        })),
        inlines(c[1]),
      ];
    case "Header":
      return [c[0], c[1], inlines(c[2])];
    case "LineBlock":
      return c.map((line) => inlines(line));
    case "BulletList":
      return c.map((item) => blocks(item));
    case "OrderedList":
      return [c[0], c[1].map((item) => blocks(item))];
    case "DefinitionList":
      return c.map(([term, definitions]) => [inlines(term), definitions.map((d) => blocks(d))]);
    case "Div":
      return [c[0], blocks(c[1])];
    case "Figure":
      return [c[0], mapCaption(c[1], blocks, inlines), blocks(c[2])];
    case "Table": {
      const [attr, caption, specs, head, bodies, foot] = c;
      const rows = (list) => list.map((row) => mapRow(row, blocks));
      return [
        attr,
        mapCaption(caption, blocks, inlines),
        specs,
        [head[0], rows(head[1])],
        bodies.map((body) => [body[0], body[1], rows(body[2]), rows(body[3])]),
        [foot[0], rows(foot[1])],
      ];
    }
    case "MetaMap":
      return Object.fromEntries(Object.entries(c).map(([key, value]) => [key, meta(value)]));
    case "MetaList":
      return c.map((value) => meta(value));
    default:
      return c;
  }
}

function mapCaption([short, long], blocks, inlines) {
  return [short === null ? null : inlines(short), blocks(long)];
}

function mapRow([attr, cells], blocks) {
  return [attr, cells.map((cell) => [cell[0], cell[1], cell[2], cell[3], blocks(cell[4])])];
}

function rebuild(node, blocks, inlines, meta) {
  if (node === null || typeof node !== "object" || typeof node.t !== "string") {
    throw new TypeError(`A Pandoc AST node must be an object with a "t" string, not ${JSON.stringify(node)}.`);
  }
  if (!("c" in node)) return { t: node.t };
  return { t: node.t, c: mapContent(node.t, node.c, blocks, inlines, meta) };
}

function spliceResult(node, result, name) {
  if (result === undefined) return [node];
  if (Array.isArray(result)) {
    for (const item of result) checkNode(item, name);
    return result;
  }
  checkNode(result, name);
  return [result];
}

function checkNode(value, name) {
  if (value === null || typeof value !== "object" || typeof value.t !== "string") {
    throw new TypeError(
      `The ${name} visitor returned ${JSON.stringify(value)}. Return undefined, a node or an array of nodes.`,
    );
  }
}

/**
 * Applies filter visitors to each node and returns a new document.
 *
 * The walk is bottom-up. It visits the children of a node before the node,
 * so a visitor gets a node with filtered children. The walk reaches the
 * blocks and inlines in metadata, notes, table cells and captions too.
 *
 * A `block` or `inline` visitor returns `undefined` to keep the node, a
 * node to replace it, or an array of nodes. An empty array deletes the node.
 * An array with more nodes puts all of them in the place of the node. The
 * walk does not visit the nodes that a visitor returns.
 *
 * The `meta` visitor gets the filtered metadata object last. It returns
 * `undefined` to keep the object, or a new object.
 *
 * The walk does not change `doc`. Each visitor gets a copy of the node.
 */
export function walk(doc, visitors = {}) {
  if (doc === null || typeof doc !== "object" || !Array.isArray(doc.blocks)) {
    throw new TypeError("walk needs a Pandoc document with a blocks array.");
  }
  const { block, inline, meta } = visitors;
  const list = (visitor, name) => (nodes) => {
    if (!Array.isArray(nodes)) {
      throw new TypeError(`Expected an array of ${name} nodes, not ${JSON.stringify(nodes)}.`);
    }
    return nodes.flatMap((node) => {
      const filtered = rebuild(node, blocks, inlines, metaValue);
      return spliceResult(filtered, visitor === undefined ? undefined : visitor(filtered), name);
    });
  };
  const blocks = list(block, "block");
  const inlines = list(inline, "inline");
  const metaValue = (value) => rebuild(value, blocks, inlines, metaValue);

  // The depth check runs before the copy, so a deep document cannot
  // overflow the stack in `structuredClone` or in the walk.
  checkDepth(doc, "walk");
  const copy = structuredClone(doc);
  const filteredBlocks = blocks(copy.blocks);
  let filteredMeta = Object.fromEntries(
    Object.entries(copy.meta ?? {}).map(([key, value]) => [key, metaValue(value)]),
  );
  if (meta !== undefined) {
    const result = meta(filteredMeta);
    if (result !== undefined) {
      if (result === null || typeof result !== "object" || Array.isArray(result)) {
        throw new TypeError("The meta visitor must return undefined or an object.");
      }
      filteredMeta = result;
    }
  }
  return {
    "pandoc-api-version": copy["pandoc-api-version"] ?? [...PANDOC_API_VERSION],
    meta: filteredMeta,
    blocks: filteredBlocks,
  };
}

/**
 * Throws a `WeavonError` when a value nests deeper than `MAX_WALK_DEPTH`.
 * The check uses an explicit stack, so it cannot overflow.
 */
function checkDepth(root, name) {
  const stack = [[root, 0]];
  while (stack.length > 0) {
    const [value, level] = stack.pop();
    if (value === null || typeof value !== "object") continue;
    if (level > MAX_WALK_DEPTH) throw tooDeep(name);
    for (const child of Array.isArray(value) ? value : Object.values(value)) {
      if (child !== null && typeof child === "object") stack.push([child, level + 1]);
    }
  }
}

/**
 * Returns the plain text of a document, a node, a metadata value or an
 * array of nodes. Spaces and line breaks become one space. Blocks are
 * separated by a new line. Notes and raw content give no text.
 */
export function stringify(value) {
  checkDepth(value, "stringify");
  return stringifyValue(value);
}

function stringifyValue(value) {
  if (Array.isArray(value)) {
    const separator = value.length > 0 && isBlock(value[0]) ? "\n" : "";
    return value.map((node) => stringifyValue(node)).join(separator);
  }
  if (value === null || typeof value !== "object") return "";
  if (Array.isArray(value.blocks) && value.t === undefined) return stringifyValue(value.blocks);
  const { t, c } = value;
  switch (t) {
    case "Str":
    case "MetaString":
      return c;
    case "Code":
    case "Math":
    case "CodeBlock":
      return c[1];
    case "Space":
    case "SoftBreak":
    case "LineBreak":
      return " ";
    case "Note":
    case "RawInline":
    case "RawBlock":
    case "HorizontalRule":
      return "";
    case "MetaBool":
      return String(c);
    case "Cite":
      return stringifyValue(c[1]);
    case "Quoted":
      return c[0].t === "DoubleQuote" ? `“${stringifyValue(c[1])}”` : `‘${stringifyValue(c[1])}’`;
    default: {
      const parts = [];
      const collect = (nodes) => {
        parts.push(stringifyValue(nodes));
        return nodes;
      };
      const collectMeta = (node) => {
        parts.push(stringifyValue(node));
        return node;
      };
      mapContent(t, c, collect, collect, collectMeta);
      return parts.filter((part) => part.length > 0).join(isBlock(value) ? "\n" : "");
    }
  }
}

const BLOCK_TYPES = new Set([
  "Plain", "Para", "LineBlock", "CodeBlock", "RawBlock", "BlockQuote", "OrderedList",
  "BulletList", "DefinitionList", "Header", "HorizontalRule", "Table", "Figure", "Div",
]);

function isBlock(node) {
  return node !== null && typeof node === "object" && BLOCK_TYPES.has(node.t);
}

// Builders. Each one makes a node with the exact Pandoc JSON shape.

/** Makes an attribute triple: `[identifier, classes, [[key, value], ...]]`. */
export function attr(identifier = "", classes = [], attributes = []) {
  return [identifier, [...classes], attributes.map(([key, value]) => [key, value])];
}

const toAttr = (value) => value ?? attr();

export const str = (text) => ({ t: "Str", c: text });
export const space = () => ({ t: "Space" });
export const softBreak = () => ({ t: "SoftBreak" });
export const lineBreak = () => ({ t: "LineBreak" });
export const emph = (content) => ({ t: "Emph", c: [...content] });
export const strong = (content) => ({ t: "Strong", c: [...content] });
export const strikeout = (content) => ({ t: "Strikeout", c: [...content] });
export const underline = (content) => ({ t: "Underline", c: [...content] });
export const superscript = (content) => ({ t: "Superscript", c: [...content] });
export const subscript = (content) => ({ t: "Subscript", c: [...content] });
export const smallCaps = (content) => ({ t: "SmallCaps", c: [...content] });
export const quoted = (content, kind = "DoubleQuote") => ({ t: "Quoted", c: [{ t: kind }, [...content]] });
export const code = (text, attributes) => ({ t: "Code", c: [toAttr(attributes), text] });
export const math = (text, display = false) => ({
  t: "Math",
  c: [{ t: display ? "DisplayMath" : "InlineMath" }, text],
});
export const rawInline = (format, text) => ({ t: "RawInline", c: [format, text] });
export const link = (content, url, title = "", attributes) => ({
  t: "Link",
  c: [toAttr(attributes), [...content], [url, title]],
});
export const image = (alt, url, title = "", attributes) => ({
  t: "Image",
  c: [toAttr(attributes), [...alt], [url, title]],
});
export const span = (content, attributes) => ({ t: "Span", c: [toAttr(attributes), [...content]] });
export const note = (blocks) => ({ t: "Note", c: [...blocks] });

export const plain = (content) => ({ t: "Plain", c: [...content] });
export const para = (content) => ({ t: "Para", c: [...content] });
export const header = (level, content, attributes) => ({
  t: "Header",
  c: [level, toAttr(attributes), [...content]],
});
export const codeBlock = (text, attributes) => ({ t: "CodeBlock", c: [toAttr(attributes), text] });
export const rawBlock = (format, text) => ({ t: "RawBlock", c: [format, text] });
export const blockQuote = (blocks) => ({ t: "BlockQuote", c: [...blocks] });
export const bulletList = (items) => ({ t: "BulletList", c: items.map((item) => [...item]) });
export const orderedList = (items, start = 1, style = "Decimal", delimiter = "Period") => ({
  t: "OrderedList",
  c: [[start, { t: style }, { t: delimiter }], items.map((item) => [...item])],
});
export const definitionList = (entries) => ({
  t: "DefinitionList",
  c: entries.map(([term, definitions]) => [[...term], definitions.map((d) => [...d])]),
});
export const horizontalRule = () => ({ t: "HorizontalRule" });
export const div = (blocks, attributes) => ({ t: "Div", c: [toAttr(attributes), [...blocks]] });
export const figure = (blocks, caption = [], attributes) => ({
  t: "Figure",
  c: [toAttr(attributes), [null, [...caption]], [...blocks]],
});

const cell = (blocks) => [attr(), { t: "AlignDefault" }, 1, 1, [...blocks]];
const row = (cells) => [attr(), cells.map(cell)];

/**
 * Makes a simple table. `head` is one row, and each cell of a row is an
 * array of blocks. Each column has the default alignment and width.
 */
export function table(head, rows, caption = [], attributes) {
  // A loop, not `Math.max(...rows)`: a spread of many rows overflows the
  // argument limit.
  let columns = head.length;
  for (const r of rows) columns = Math.max(columns, r.length);
  const specs = Array.from({ length: columns }, () => [{ t: "AlignDefault" }, { t: "ColWidthDefault" }]);
  return {
    t: "Table",
    c: [
      toAttr(attributes),
      [null, [...caption]],
      specs,
      [attr(), head.length > 0 ? [row(head)] : []],
      [[attr(), 0, [], rows.map(row)]],
      [attr(), []],
    ],
  };
}

export const metaString = (text) => ({ t: "MetaString", c: text });
export const metaBool = (value) => ({ t: "MetaBool", c: value });
export const metaInlines = (content) => ({ t: "MetaInlines", c: [...content] });
export const metaBlocks = (blocks) => ({ t: "MetaBlocks", c: [...blocks] });
export const metaList = (values) => ({ t: "MetaList", c: [...values] });
export const metaMap = (entries) => ({ t: "MetaMap", c: { ...entries } });

/** Makes a document from blocks and metadata. */
export function doc(blocks = [], meta = {}) {
  return { "pandoc-api-version": [...PANDOC_API_VERSION], meta: { ...meta }, blocks: [...blocks] };
}
