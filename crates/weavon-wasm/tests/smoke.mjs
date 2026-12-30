// Runs the compiled Weavon WebAssembly module in Node.js.
//
//   node crates/weavon-wasm/tests/smoke.mjs <path to weavon_wasm.wasm> [--with-pdf]
//
// `--with-pdf` also tests PDF output: use it for a module with the `pdf`
// feature. The script exits with code 1 when a check fails.

import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { dirname, join } from "node:path";

const here = dirname(fileURLToPath(import.meta.url));
const {
  createWeavon,
  createWeavonOnDemand,
  createWeavonSync,
  createWeavonWorker,
  serveWorker,
  WeavonError,
  WeavonWasm,
  ResultCode,
} = await import(join(here, "..", "js", "weavon.mjs"));
const { nodeWorker } = await import("./backends.mjs");
const { coreChecks } = await import("./core_checks.mjs");
const { playgroundChecks } = await import("./playground.mjs");

const args = process.argv.slice(2);
const wasmPath = args.find((arg) => !arg.startsWith("--"));
const withPdf = args.includes("--with-pdf");
if (!wasmPath) {
  console.error("usage: node smoke.mjs <weavon_wasm.wasm> [--with-pdf]");
  process.exit(2);
}

const wasmBytes = await readFile(wasmPath);
const weavon = await createWeavon(wasmBytes);

// A PNG image of 1 x 1 pixel.
const PNG_BASE64 =
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

let passed = 0;
let failed = 0;

async function check(name, test) {
  try {
    await test();
    passed += 1;
    console.log(`ok   ${name}`);
  } catch (error) {
    failed += 1;
    console.log(`FAIL ${name}\n     ${error.stack ?? error}`);
  }
}

/** Asserts that `call` throws a `WeavonError` with `code` and returns it. */
function rejects(call, code, pattern) {
  let caught;
  try {
    call();
  } catch (error) {
    caught = error;
  }
  assert.ok(caught instanceof WeavonError, `expected a WeavonError, got ${caught}`);
  assert.equal(caught.code, code, caught.message);
  if (pattern) {
    assert.match(caught.message, pattern);
  }
  return caught;
}

function includes(bytes, text) {
  return Buffer.from(bytes).includes(Buffer.from(text, "latin1"));
}

async function rawInstance() {
  const module = await WebAssembly.compile(wasmBytes);
  const imports = { weavon_host: { hooks: () => 0 } };
  for (const { module: name, name: field } of WebAssembly.Module.imports(module)) {
    imports[name] ??= {};
    imports[name][field] ??= () => {
      throw new Error(`placeholder ${name}.${field} was called`);
    };
  }
  return WebAssembly.instantiate(module, imports);
}

await check("version lists the versions and features", () => {
  const version = weavon.version();
  assert.equal(version.pandoc_version, "3.15");
  assert.match(version.version, /^\d+\.\d+\.\d+/);
  assert.ok(version.features.includes("markdown"));
  assert.ok(version.features.includes("html"));
  assert.equal(version.features.includes("pdf"), withPdf);
});

await check("sniffFormat finds text and ZIP formats", () => {
  assert.equal(weavon.sniffFormat("<!DOCTYPE html><html><body></body></html>"), "html");
  assert.equal(weavon.sniffFormat("\\documentclass{article}\n"), "latex");
  assert.equal(weavon.sniffFormat("plain words"), null);
  assert.equal(weavon.sniffFormat(new Uint8Array(0)), null);
  const name = Buffer.from("word/document.xml");
  const header = Buffer.alloc(30);
  header.write("PK\x03\x04\x14", 0, "latin1");
  header.writeUInt16LE(name.length, 26);
  assert.equal(weavon.sniffFormat(Buffer.concat([header, name])), "docx");
  assert.equal(weavon.sniffFormat("%PDF-1.7\n1 0 obj\n"), "pdf");
  assert.equal(weavon.sniffFormat("Explain %PDF-1.7\n"), null);
});

await check("convert writes HTML from Markdown", () => {
  assert.equal(weavon.convert({ input: "*hi*", to: "html" }), "<p><em>hi</em></p>\n");
  const bytes = new TextEncoder().encode("# Title\n\nText");
  const html = weavon.convert({ input: bytes, from: "markdown", to: "html" });
  assert.equal(html, '<h1 id="title">Title</h1>\n<p>Text</p>\n');
});

await check("convert writes a standalone document", () => {
  const html = weavon.convert({ input: "---\ntitle: Doc\n---\n\nBody", to: "html", standalone: true });
  assert.ok(html.startsWith("<!DOCTYPE html>"), html);
  assert.ok(html.includes("<title>Doc</title>"), html);
});

await check("convert writes SVG math in native mode", () => {
  const html = weavon.convert({ input: "$x^2$", to: "html", math: "svg" });
  assert.ok(html.includes("<svg"), html);
});

await check("convertWithLog returns output and structured Pandoc warnings", () => {
  const clean = weavon.convertWithLog({ input: "*hi*", to: "html" });
  assert.equal(clean.output, "<p><em>hi</em></p>\n");
  assert.deepEqual(clean.log, []);
  assert.deepEqual(clean.diagnostics, []);

  const warned = weavon.convertWithLog({
    input: "[dup]: https://a.example\n[dup]: https://b.example\n\n[dup]\n",
    from: "markdown",
    to: "html",
  });
  assert.ok(warned.output.includes("https://b.example"), warned.output);
  assert.ok(Array.isArray(warned.log) && warned.log.length >= 1);
  assert.equal(warned.log[0].type, "DuplicateLinkReference");
  assert.equal(warned.log[0].verbosity, "WARNING");
  assert.equal(warned.log[0].contents, "[dup]");
  assert.match(warned.log[0].pretty, /Duplicate link reference/);

  const asBytes = weavon.convertBytesWithLog({ input: "*hi*", to: "html" });
  assert.ok(asBytes.output instanceof Uint8Array);
  assert.equal(new TextDecoder().decode(asBytes.output), "<p><em>hi</em></p>\n");
  assert.deepEqual(asBytes.log, []);
});

await check("convert supports extended Pandoc options", () => {
  const html = weavon.convert({
    input: "# One\n\n## Two\n\n<!-- hidden -->\n\ncafé $x^2$\n",
    to: "html",
    standalone: true,
    toc: true,
    tocDepth: 1,
    numberSections: true,
    sectionDivs: true,
    idPrefix: "p-",
    stripComments: true,
    ascii: true,
    htmlMathMethod: "katex",
    metadata: { title: "Custom" },
    variables: { lang: "de" },
    titlePrefix: "Site",
  });
  assert.ok(html.includes('id="p-TOC"'), html);
  assert.ok(html.includes('href="#p-one"'), html);
  assert.ok(!html.includes('href="#p-two"'), html);
  assert.ok(html.includes('data-number="1"'), html);
  assert.ok(html.includes('<section id="p-one"'), html);
  assert.ok(!html.includes("hidden"), html);
  assert.ok(!html.includes("café"), html);
  assert.ok(html.includes('lang="de"'), html);
  assert.ok(html.includes("<title>Site &#x2013; Custom</title>"), html);
});

await check("convert in compat mode gives the output of Pandoc", () => {
  const html = weavon.convert({ input: "*hi* $x$", to: "html", compat: "pandoc-3.14" });
  // <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> wraps the line before the MathML element.
  assert.ok(html.startsWith('<p><em>hi</em>\n<math xmlns="http://www.w3.org/1998/Math/MathML" display="inline"'), html);
});

await check("compat mode refuses SVG math", () => {
  rejects(
    () => weavon.convert({ input: "$x$", to: "html", math: "svg", compat: "pandoc-3.14" }),
    ResultCode.INVALID_ARG,
    /native mode/,
  );
});

await check("diff marks the changes", () => {
  const marked = weavon.diff({ old: "one two\n", new: "one three\n" });
  assert.match(marked, /\{--two--\}|\{~~two~>three~~\}/);
  const html = weavon.diff({ old: "a\n", new: "b\n", to: "html", author: "Ann" });
  assert.ok(html.includes("Ann"), html);
});

await check("chunk gives one object for each chunk", () => {
  const chunks = weavon.chunk({
    input: "# One\n\nAlpha beta.\n\n# Two\n\nGamma delta.\n",
    maxTokens: 64,
  });
  assert.ok(chunks.length >= 2);
  assert.deepEqual(chunks[0].heading_path, ["One"]);
  assert.equal(typeof chunks[0].markdown, "string");
});

await check("lint writes JSON, SARIF and human output", () => {
  const input = "# A\n\n### C\n\n[x](#missing)\n";
  const findings = weavon.lint({ input });
  assert.ok(Array.isArray(findings) && findings.length > 0);
  assert.equal(typeof findings[0].code, "string");
  const sarif = weavon.lint({ input, format: "sarif" });
  assert.equal(sarif.version, "2.1.0");
  assert.equal(typeof weavon.lint({ input, format: "human" }), "string");
});

await check("inspect, extract and check give the same block addresses", () => {
  const input = "# Title\n\nSee [the start](#tilte).\n";
  const options = { input, from: "markdown", source: "notes.md" };
  const inspected = weavon.inspect(options);
  assert.deepEqual(inspected.parts.map((part) => part.address), ["notes.md#b1", "notes.md#b2"]);
  assert.equal(inspected.revision.source, "notes.md");
  const block = weavon.extract({ ...options, address: "b2" });
  assert.equal(block.text, "See [the start](#tilte).");
  assert.equal(block.address, "notes.md#b2");
  const findings = weavon.check(options).findings;
  assert.deepEqual(findings.map((finding) => [finding.code, finding.address]), [["W005", "notes.md#b2"]]);
  const bytes = new TextEncoder().encode(input);
  assert.deepEqual(weavon.inspect({ input: bytes, source: "notes.md" }), inspected);
  rejects(() => weavon.extract({ ...options, address: "b9" }), ResultCode.INVALID_ARG, /no block b9/);
});

await check("errors are clean and leave the instance usable", () => {
  rejects(() => weavon.convert({ input: "a", to: "no-such-format" }), ResultCode.CONVERT);
  rejects(() => weavon.convert({ input: "a", to: "html", standlone: true }), ResultCode.INVALID_ARG, /standlone/);
  rejects(() => weavon.convert({ input: "a", inputBase64: "YQ==", to: "html" }), ResultCode.INVALID_ARG, /not both/);
  rejects(
    () => weavon.convert({ input: "![](a.png)", to: "html", media: { "../a.png": PNG_BASE64 } }),
    ResultCode.INVALID_ARG,
    /safe/,
  );
  rejects(() => weavon.lint({ input: "a", format: "xml" }), ResultCode.INVALID_ARG);
  assert.equal(weavon.convert({ input: "*ok*", to: "html" }), "<p><em>ok</em></p>\n");
});

await check("the wrapper rejects conflicting and malformed options", () => {
  const binary = new Uint8Array([97]);
  rejects(
    () => weavon.convert({ input: binary, inputBase64: "Yg==", to: "html" }),
    ResultCode.INVALID_ARG,
    /input or inputBase64, not both/,
  );
  rejects(
    () => weavon.convert({ inputBase64: "Yg==", input: binary, to: "html" }),
    ResultCode.INVALID_ARG,
    /not both/,
  );
  rejects(
    () => weavon.chunk({ input: "a", maxTokens: 10, max_tokens: 20 }),
    ResultCode.INVALID_ARG,
    /"max_tokens" two times/,
  );
  rejects(
    () => weavon.convert({ input: "a", to: "html", media: [PNG_BASE64] }),
    ResultCode.INVALID_ARG,
    /media option must be an object/,
  );
  rejects(() => weavon.convert(["a"]), ResultCode.INVALID_ARG, /must be an object/);
  // A key of `Object.prototype` is not a field name: the module gets the key
  // as it is and rejects it by name.
  rejects(() => weavon.convert({ input: "a", to: "html", toString: 1 }), ResultCode.INVALID_ARG, /unknown field `toString`/);
  rejects(() => weavon.convert({ input: "a", to: "html", constructor: 1 }), ResultCode.INVALID_ARG, /unknown field `constructor`/);
  const proto = JSON.parse('{"input": "a", "to": "html", "__proto__": 1}');
  rejects(() => weavon.convert(proto), ResultCode.INVALID_ARG, /unknown field `__proto__`/);
  assert.equal(weavon.convert({ input: binary, to: "html" }), "<p>a</p>\n");
});

/** Makes an instance over fake exports. `free` runs for `result_free`. */
function fakeInstance(code, message, free) {
  const memory = new WebAssembly.Memory({ initial: 1 });
  const payload = new TextEncoder().encode(JSON.stringify({ error: message }));
  new Uint8Array(memory.buffer, 64, payload.length).set(payload);
  const exports = {
    memory,
    weavon_wasm_alloc: () => 1024,
    weavon_wasm_dealloc: () => {},
    weavon_wasm_add_part: () => {},
    weavon_wasm_result_code: () => code,
    weavon_wasm_result_ptr: () => 64,
    weavon_wasm_result_len: () => payload.length,
    weavon_wasm_result_free: free,
  };
  for (const name of [
    "version", "sniff_format", "convert", "diff", "chunk", "lint", "inspect", "extract", "check",
  ]) {
    exports[`weavon_wasm_${name}`] = () => 8;
  }
  return new WeavonWasm({ exports });
}

await check("a failed cleanup does not hide the error of the operation", () => {
  const instance = fakeInstance(ResultCode.CONVERT, "the first error", () => {
    throw new Error("free failed");
  });
  rejects(() => instance.convert({ input: "a", to: "html" }), ResultCode.CONVERT, /the first error/);
  rejects(() => instance.convert({ input: "a", to: "html" }), ResultCode.PANIC, /free failed/);
});

await check("deep input does not overflow the stack", () => {
  for (const input of ["> ".repeat(5000) + "x", "[".repeat(20000) + "x" + "]".repeat(20000)]) {
    try {
      weavon.convert({ input, to: "json" });
    } catch (error) {
      assert.ok(error instanceof WeavonError && error.code === ResultCode.CONVERT, String(error));
    }
  }
  assert.equal(weavon.convert({ input: "*ok*", to: "html" }), "<p><em>ok</em></p>\n");
});

if (withPdf) {
  await check("PDF with an inline PNG image is tagged and reproducible", () => {
    const options = {
      input: `# Title\n\nText.\n\n![A dot](data:image/png;base64,${PNG_BASE64})\n`,
      to: "pdf",
      pdfEngine: "embedded",
      sourceDateEpoch: 1_700_000_000,
    };
    const pdf = weavon.convertBytes(options);
    assert.equal(Buffer.from(pdf.subarray(0, 8)).toString("latin1"), "%PDF-1.7");
    for (const marker of ["/Subtype /Image", "/MarkInfo", "/StructTreeRoot"]) {
      assert.ok(includes(pdf, marker), marker);
    }
    assert.deepEqual(weavon.convertBytes(options), pdf);
    const withLog = weavon.convertWithLog(options);
    assert.ok(withLog.output instanceof Uint8Array);
    assert.deepEqual(withLog.output, pdf);
    assert.ok(Array.isArray(withLog.log));
    rejects(() => weavon.convert(options), ResultCode.INVALID_ARG, /binary/);
  });

  await check("PDF conversion reports missing glyphs separately from the Pandoc log", () => {
    const options = { input: "<p>你好</p>", from: "html", to: "pdf", standalone: true };
    for (const result of [weavon.convertWithLog(options), weavon.convertBytesWithLog(options)]) {
      assert.ok(result.output instanceof Uint8Array);
      assert.deepEqual(result.log, []);
      assert.ok(result.diagnostics.some((entry) =>
        entry.code === "W_PDF_GLYPH_MISSING" && entry.severity === "warning"
      ), JSON.stringify(result.diagnostics));
    }
  });

  await check("PDF reads images from the media map", () => {
    const media = { "img/dot.png": Buffer.from(PNG_BASE64, "base64") };
    const pdf = weavon.convertBytes({ input: "![A dot](img/dot.png)\n", to: "pdf", media });
    assert.ok(includes(pdf, "/Subtype /Image"));
  });

  await check("PDF input converts to Markdown in native mode only", () => {
    const source = "# Title\n\nHello *world* paragraph.\n\n- one\n- two\n";
    const pdf = weavon.convertBytes({ input: source, to: "pdf" });
    assert.equal(weavon.sniffFormat(pdf), "pdf");
    assert.equal(weavon.convert({ input: pdf, from: "pdf", to: "markdown" }), source);
    assert.equal(weavon.convert({ input: pdf, to: "markdown" }), source);
    rejects(
      () => weavon.convert({ input: pdf, from: "pdf", to: "markdown", compat: "pandoc-3.14" }),
      ResultCode.CONVERT,
      /^Unknown input format 'pdf'\nPandoc can convert to PDF, but not from PDF\.$/,
    );
  });

  await check("diff writes PDF", () => {
    const pdf = weavon.diff({ old: "a\n", new: "b\n", to: "pdf" });
    assert.ok(pdf instanceof Uint8Array);
    assert.ok(includes(pdf.subarray(0, 8), "%PDF-1.7"));
  });
} else {
  await check("PDF output needs the pdf feature", () => {
    rejects(() => weavon.convertBytes({ input: "a", to: "pdf" }), ResultCode.INVALID_ARG, /feature/);
  });

  await check("PDF input needs the pdf feature", () => {
    const pdf = new TextEncoder().encode("%PDF-1.7\n%%EOF\n");
    for (const from of ["pdf", undefined]) {
      rejects(() => weavon.convert({ input: pdf, from, to: "markdown" }), ResultCode.CONVERT, /^Unknown input format 'pdf'/);
    }
  });
}

// The checks below call the exports directly.
const raw = await rawInstance();
const exports = raw.exports;

function rawCall(name, bytes) {
  let pointer = 0;
  if (bytes.length > 0) {
    pointer = exports.weavon_wasm_alloc(bytes.length) >>> 0;
    new Uint8Array(exports.memory.buffer, pointer, bytes.length).set(bytes);
  }
  const result = exports[name](pointer, bytes.length);
  try {
    const code = exports.weavon_wasm_result_code(result);
    const length = exports.weavon_wasm_result_len(result) >>> 0;
    const data = new Uint8Array(exports.memory.buffer, exports.weavon_wasm_result_ptr(result) >>> 0, length).slice();
    return { code, text: new TextDecoder().decode(data) };
  } finally {
    exports.weavon_wasm_result_free(result);
    if (pointer !== 0) {
      exports.weavon_wasm_dealloc(pointer, bytes.length);
    }
  }
}

await check("conflicting camelCase option aliases name the JS options", () => {
  rejects(
    () => weavon.convert({ input: "$x$", to: "html", math: "mathml", htmlMathMethod: "plain" }),
    ResultCode.INVALID_ARG,
    /give math or htmlMathMethod, not both\./,
  );
  rejects(
    () => weavon.convert({ input: "# A", to: "html", toc: true, tableOfContents: false }),
    ResultCode.INVALID_ARG,
    /give toc or tableOfContents, not both\./,
  );
});

await check("the ABI rejects invalid requests", () => {
  const notJson = rawCall("weavon_wasm_convert", new TextEncoder().encode("{not json"));
  assert.equal(notJson.code, ResultCode.INVALID_ARG);
  assert.match(JSON.parse(notJson.text).error, /not valid/);
  const notUtf8 = rawCall("weavon_wasm_convert", new Uint8Array([0x7b, 0xff, 0x7d]));
  assert.equal(notUtf8.code, ResultCode.UTF8);
  // A null pointer with a length, and a length above the limit.
  assert.equal(exports.weavon_wasm_result_code(exports.weavon_wasm_convert(0, 4)), ResultCode.INVALID_ARG);
  assert.equal(exports.weavon_wasm_alloc(0), 0);
  assert.equal(exports.weavon_wasm_alloc(128 * 1024 * 1024 + 1), 0);
  assert.equal(exports.weavon_wasm_result_code(0), -1);
  assert.equal(exports.weavon_wasm_result_len(0), 0);
  exports.weavon_wasm_result_free(0);
});

await check("memory stays stable across 50 conversions", () => {
  const instance = new WeavonWasm(raw);
  const input = Array.from({ length: 2000 }, (_, i) => `## Part ${i}\n\nSome *text* with $x_${i}$ and [a link](#p${i}).\n`).join("\n");
  for (let i = 0; i < 5; i += 1) {
    instance.convert({ input, to: "html", math: "svg" });
  }
  const before = exports.memory.buffer.byteLength;
  let output = "";
  for (let i = 0; i < 50; i += 1) {
    output = instance.convert({ input, to: "html", math: "svg" });
  }
  assert.ok(output.includes("Part 1999"));
  const after = exports.memory.buffer.byteLength;
  assert.equal(after, before, `memory grew from ${before} to ${after} bytes`);
  console.log(`     linear memory: ${(after / 1048576).toFixed(1)} MiB`);
});

for (const [name, run] of coreChecks(weavon, { ResultCode, lua: false })) {
  await check(name, run);
}

function exhaustStack(instance) {
  const depth = (left) => {
    try {
      return depth(left);
    } catch (error) {
      if (left.frames-- > 0) {
        throw error;
      }
      try {
        instance.convert({ input: "*a*".repeat(100), to: "html" });
      } catch (failure) {
        return failure;
      }
      return null;
    }
  };
  for (let frames = 0; frames < 4000; frames += 10) {
    const error = depth({ frames });
    if (error instanceof WeavonError && error.code === ResultCode.PANIC) {
      return error;
    }
  }
  throw new Error("no call stopped with a trap");
}

await check("a call after a trap starts a new instance", async () => {
  const instance = await createWeavon(wasmBytes);
  for (let round = 0; round < 3; round += 1) {
    assert.match(exhaustStack(instance).message, /internal error/);
    assert.equal(instance.convert({ input: "*ok*", to: "html" }), "<p><em>ok</em></p>\n");
    exhaustStack(instance);
    assert.equal(await instance.convertAsync({ input: "*ok*", to: "html" }), "<p><em>ok</em></p>\n");
  }
});

await check("a thread that refuses a synchronous start can restart the module", async () => {
  const instance = createWeavonSync(new WebAssembly.Module(wasmBytes));
  exhaustStack(instance);
  const { Instance } = WebAssembly;
  WebAssembly.Instance = class {
    constructor() {
      throw new RangeError("the buffer is too large");
    }
  };
  try {
    rejects(() => instance.convert({ input: "a", to: "html" }), ResultCode.PANIC, /await weavon\.restart\(\)/);
    await instance.restart();
    assert.equal(instance.convert({ input: "a", to: "html" }), "<p>a</p>\n");
  } finally {
    WebAssembly.Instance = Instance;
  }
});

await check("a callback can call the same module", () => {
  const inner = () => weavon.convert({ input: "b", to: "html", timeoutMs: 60_000 });
  const filter = (document) => {
    document.blocks.push({ t: "RawBlock", c: ["html", inner()] });
  };
  const options = { input: "a", to: "html", filters: [filter], timeoutMs: 60_000 };
  assert.equal(weavon.convert(options), "<p>a</p>\n<p>b</p>\n");
});

const worker = await nodeWorker(wasmBytes);

await check("a worker gives the results of the module", async () => {
  const stages = [];
  const filter = async (document) => {
    document.blocks.push({ t: "Para", c: [{ t: "Str", c: "end" }] });
  };
  const options = {
    input: "!include part.md",
    from: "markdown",
    to: "html",
    enableInclude: true,
    readFile: async (path) => (path === "part.md" ? "*a*" : null),
    filters: [filter],
  };
  const output = await worker.convertAsync({ ...options, progress: ({ stage }) => stages.push(stage) });
  assert.equal(output, "<p><em>a</em></p>\n<p>end</p>\n");
  assert.equal(output, await weavon.convertAsync(options));
  assert.deepEqual(stages, ["read", "include", "filter", "write"]);
  const inputs = Array.from({ length: 12 }, (_, i) => `# ${i}`);
  const outputs = await Promise.all(inputs.map((input) => worker.convertAsync({ input, to: "plain" })));
  assert.deepEqual(outputs, inputs.map((input) => weavon.convert({ input, to: "plain" })));
});

await check("callbacks of many worker calls can call the worker", async () => {
  const filter = async (document) => {
    const inner = await worker.convertAsync({ input: "*in*", to: "html" });
    document.blocks.push({ t: "RawBlock", c: ["html", inner] });
  };
  const inputs = Array.from({ length: 12 }, (_, i) => `n${i}`);
  const outputs = await Promise.all(inputs.map((input) => worker.convertAsync({ input, to: "html", filters: [filter] })));
  assert.deepEqual(outputs, inputs.map((input) => `<p>${input}</p>\n<p><em>in</em></p>\n`));
});

await check("a worker reports each error and works again", async () => {
  const good = () => worker.convertAsync({ input: "*ok*", to: "html" });
  const stopped = [
    [{ input: "a", to: "nope" }, ResultCode.CONVERT, /nope/],
    [{ input: "a", to: "html", notAnOption: 1 }, ResultCode.INVALID_ARG, /notAnOption/],
    [{ input: "a", to: "html", progress: () => { throw new Error("full"); } }, ResultCode.CONVERT, /progress callback failed: full/],
    [{ input: "a", to: "html", signal: AbortSignal.abort() }, ResultCode.CANCELLED],
    [{ input: "a\n\n".repeat(200_000), to: "html", timeoutMs: 20 }, ResultCode.TIMEOUT],
    [{ input: "!include a.md", to: "html", enableInclude: true, readFile: () => new Promise(() => {}), timeoutMs: 50 }, ResultCode.TIMEOUT],
  ];
  for (const [options, code, pattern = /./] of stopped) {
    const error = await worker.convertAsync({ from: "markdown", ...options }).then(assert.fail, (reason) => reason);
    assert.ok(error instanceof WeavonError, String(error.stack));
    assert.equal(error.code, code, error.message);
    assert.match(error.message, pattern);
    assert.equal(await good(), "<p><em>ok</em></p>\n");
  }
});
await worker.close();

function localWorker(terminate = () => {}) {
  const port = { postMessage: (data) => queueMicrotask(() => local.onmessage({ data })) };
  const local = { terminate, postMessage: (data) => setTimeout(() => port.onmessage({ data })) };
  serveWorker(port);
  return local;
}

await check("a thread that does not end releases its place", async () => {
  const unhandled = [];
  const record = (reason) => unhandled.push(reason);
  process.on("unhandledRejection", record);
  const spawn = () => localWorker(() => Promise.reject(new Error("no end")));
  const local = await createWeavonWorker(wasmBytes, { spawn });
  const options = { input: "a", to: "html", timeoutMs: 2_000 };
  for (let call = 0; call < 5; call += 1) {
    const controller = new AbortController();
    const stopped = local.convertAsync({ ...options, signal: controller.signal });
    setTimeout(() => controller.abort());
    await assert.rejects(stopped, { code: ResultCode.CANCELLED });
  }
  assert.equal(await local.convertAsync(options), "<p>a</p>\n");
  await new Promise((resolve) => setTimeout(resolve, 10));
  process.off("unhandledRejection", record);
  assert.deepEqual(unhandled, []);
});

await check("a trap in a worker ends the call before its callbacks run", async () => {
  const { Instance, RuntimeError } = WebAssembly;
  let traps = 1;
  WebAssembly.Instance = class {
    constructor(...parts) {
      const { exports } = new Instance(...parts);
      const convert = (...request) => {
        const result = exports.weavon_wasm_convert(...request);
        if (traps > 0) {
          traps -= 1;
          throw new RuntimeError("unreachable");
        }
        return result;
      };
      return { exports: { ...exports, weavon_wasm_convert: convert } };
    }
  };
  const asked = [];
  const options = {
    input: "!include part.md",
    from: "markdown",
    to: "html",
    enableInclude: true,
    readFile: async (path) => {
      asked.push(path);
      return "*a*";
    },
  };
  try {
    const local = await createWeavonWorker(wasmBytes, { spawn: () => localWorker() });
    await assert.rejects(local.convertAsync(options), { code: ResultCode.PANIC });
    assert.deepEqual(asked, []);
    assert.equal(await local.convertAsync(options), "<p><em>a</em></p>\n");
  } finally {
    WebAssembly.Instance = Instance;
  }
});

await check("an on-demand client loads the complete module on the first call that needs it", async () => {
  const names = async () => ({ input: ["html", "markdown"], output: ["html", "markdown"] });
  const calls = [];
  const small = {
    formatsAsync: names,
    sendAsync: (operation, call) => {
      calls.push(operation);
      return weavon.sendAsync(operation, call);
    },
  };
  let loads = 0;
  const start = () => {
    calls.length = 0;
    loads = 0;
    return createWeavonOnDemand(small, async () => {
      loads += 1;
      return weavon;
    });
  };
  const cases = [
    [0, (client) => client.convertAsync({ input: "*a*", from: "markdown-smart+footnotes", to: "html" })],
    [0, (client) => client.convertAsync({ input: "*a*", to: "html" })],
    [0, (client) => client.diffAsync({ old: "a", new: "b", from: "markdown", to: "html" })],
    [1, (client) => client.convertAsync({ input: "*a*", from: "markdown", to: "plain" })],
    [1, (client) => client.diffAsync({ old: "{}", new: "b", oldFormat: "json", to: "html" }).catch(() => {})],
    [1, (client) => client.convertAsync({ input: "%PDF-1.7", to: "html" }).catch(() => {})],
    [1, (client) => client.convertAsync({ inputBase64: "JVBERi0xLjc=", to: "html" }).catch(() => {})],
    [1, (client) => client.convertAsync({ input: "a", from: "markdown", to: "html", citeproc: true }).catch(() => {})],
    [1, (client) => client.formatsAsync()],
  ];
  for (const [expected, call] of cases) {
    const client = await start();
    await call(client);
    await call(client);
    assert.equal(loads, expected, String(call));
    assert.equal(calls.filter((name) => name !== "sniff_format").length, expected === 0 ? 2 : 0, String(call));
  }
  assert.deepEqual(await (await start()).formatsAsync(), weavon.formats());
});

await check("an on-demand client starts a failed load again, and a cancel does not wait for the load", async () => {
  const plain = { input: "*a*", from: "markdown", to: "plain" };
  const answers = [() => Promise.reject(new Error("offline")), async () => weavon];
  const small = { formatsAsync: async () => ({ input: ["markdown"], output: ["html"] }) };
  const client = await createWeavonOnDemand(small, () => answers.shift()());
  await assert.rejects(client.convertAsync(plain), /offline/);
  assert.equal(await client.convertAsync(plain), weavon.convert(plain));
  const waiting = await createWeavonOnDemand(small, () => new Promise(() => {}));
  const controller = new AbortController();
  const call = waiting.convertAsync({ ...plain, signal: controller.signal });
  controller.abort();
  await assert.rejects(call, { code: ResultCode.CANCELLED });
});

await check("convert localizes abstract-title from document lang", () => {
  const pandocCompat = `pandoc-${weavon.version().pandoc_version}`;
  for (const [lang, expected] of [
    ["fr", "Résumé"],
    ["fr-CA", "Résumé"],
    ["de", "Zusammenfassung"],
    ["es", "Resumen"],
    ["sr-Latn-RS", "Sažetak"],
  ]) {
    const md = `---\ntitle: Doc\nlang: ${lang}\nabstract: Body.\n---\n\nText.\n`;
    for (const compat of [pandocCompat, "native"]) {
      const html = weavon.convert({ input: md, from: "markdown", to: "html", standalone: true, compat });
      assert.ok(html.includes(`<div class="abstract-title">${expected}</div>`), `${lang} ${compat}: ${html}`);
    }
    const viaMeta = weavon.convert({
      input: "Body.\n",
      from: "markdown",
      to: "html",
      compat: pandocCompat,
      metadata: { lang },
      template: "$abstract-title$",
    });
    assert.equal(viaMeta, expected, `metadata lang=${lang}: ${viaMeta}`);
  }
  const explicit = weavon.convert({
    input: "---\ntitle: Doc\nlang: fr\nabstract-title: Sommaire\nabstract: Body.\n---\n\nText.\n",
    from: "markdown",
    to: "html",
    standalone: true,
    compat: pandocCompat,
  });
  assert.ok(explicit.includes('<div class="abstract-title">Sommaire</div>'), explicit);

  const reset = weavon.convert({
    input: "Body.\n",
    from: "markdown",
    to: "html",
    compat: pandocCompat,
    template: "$abstract-title$",
  });
  assert.equal(reset, "Abstract", `reset after lang: ${reset}`);

  if (weavon.formats().input.includes("latex")) {
    for (const compat of [pandocCompat, "native"]) {
      const german = weavon.convert({
        input: String.raw`\setdefaultlanguage{german}\figurename.`,
        from: "latex",
        to: "html",
        compat,
        template: "$abstract-title$ $body$",
      });
      assert.equal(german, "Zusammenfassung <p>Abbildung.</p>", `latex ${compat}: ${german}`);

      const overridden = weavon.convert({
        input: String.raw`\setdefaultlanguage{german}\figurename.`,
        from: "latex",
        to: "html",
        compat,
        metadata: { lang: "en" },
        template: "$abstract-title$ $body$",
      });
      assert.equal(overridden, "Abstract <p>Abbildung.</p>", `latex override ${compat}: ${overridden}`);
    }

    const afterLatex = weavon.convert({
      input: "Body.\n",
      from: "markdown",
      to: "html",
      compat: pandocCompat,
      template: "$abstract-title$ $body$",
    });
    assert.equal(afterLatex, "Abstract <p>Body.</p>", `after latex: ${afterLatex}`);
  }
});

for (const [name, run] of playgroundChecks(createWeavon, wasmBytes, weavon)) {
  await check(name, run);
}

console.log(`\n${passed} passed, ${failed} failed`);
process.exit(failed === 0 ? 0 : 1);
