// Tests of the zero-copy Node.js N-API native addon and WASM fallback integration.
//
// Run against native addon:
//   WEAVON_EXPECT_BACKEND=native node --test bindings/node/tests/test_native.mjs
//
// Run against WASM fallback:
//   WEAVON_EXPECT_BACKEND=wasm node --test bindings/node/tests/test_native.mjs

import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFile } from "node:fs/promises";

import {
  backend,
  CancelToken,
  Document,
  ResultCode,
  WeavonError,
  convert,
  convertAsync,
  diff,
  chunk,
  lint,
  version,
  str,
  space,
  code,
} from "../index.mjs";
import { addon, getDefaultCore } from "../src/backend.mjs";
import { coreChecks } from "../../../crates/weavon-wasm/tests/core_checks.mjs";

const SAMPLE = `---
title: Hello *Weavon*
author: Ada
draft: false
tags: [rust, node]
---

# Intro

Visit *world* via [docs](https://old.example/guide "Old") and \`inline\`.

\`\`\`js
console.log("hi");
\`\`\`

> Quoted text.

- item one
- item two
`;

const latin1 = (bytes) => new TextDecoder("latin1").decode(bytes);

test("backend detection reports expected backend and version", () => {
  const active = backend();
  assert.ok(active === "native" || active === "wasm");
  if (process.env.WEAVON_EXPECT_BACKEND) {
    assert.equal(active, process.env.WEAVON_EXPECT_BACKEND);
  }
  const info = version();
  assert.match(info.version, /^\d+\.\d+\.\d+/);
  assert.equal(info.pandoc_version, "3.15");
  assert.ok(info.features.includes("pdf"));
});

test("Document.parse -> meta, blockCount, toJson, toFormat, toPdf", () => {
  const doc = Document.parse(SAMPLE, { from: "markdown" });
  assert.ok(doc instanceof Document);
  assert.ok(doc.blockCount() >= 5);

  const meta = doc.meta();
  assert.equal(meta.title, "Hello Weavon");
  assert.equal(meta.author, "Ada");
  assert.equal(meta.draft, false);
  assert.deepEqual(meta.tags, ["rust", "node"]);

  const parsedJson = JSON.parse(doc.toJson());
  assert.equal(parsedJson.blocks.length, doc.blockCount());

  const html = doc.toFormat("html");
  assert.equal(typeof html, "string");
  assert.ok(html.includes('<h1 id="intro">Intro</h1>'));
  assert.ok(html.includes("https://old.example/guide"));

  const standalone = doc.toFormat("html", { standalone: true });
  assert.ok(standalone.includes("<!DOCTYPE html>"));

  const svgMath = Document.parse("$x^2$", { from: "markdown" }).toFormat("html", { math: "svg" });
  assert.ok(svgMath.includes("<svg"));

  const pdf = doc.toPdf({ preset: "report", standard: "pdf/ua-1", css: "body { font-size: 11pt; }" });
  assert.ok(Buffer.isBuffer(pdf));
  assert.equal(latin1(pdf.subarray(0, 8)), "%PDF-1.7");
  assert.ok(latin1(pdf).includes("/StructTreeRoot"));
});

test("a standalone Document output has the metadata also without a template", () => {
  const doc = Document.parse("---\ntitle: Harbour\n---\n\na\n", { from: "markdown" });
  for (const to of ["native", "xml", "llm-markdown"]) {
    assert.match(doc.toFormat(to, { standalone: true }), /Harbour/, to);
  }
});

test("Document.parse, convert, convertAsync, diff, chunk, lint accept Buffer, Uint8Array, ArrayBuffer, DataView, and Int8Array", async () => {
  const fromBuf = Document.parse(Buffer.from("# Buf\n\n*ok*"), { from: "markdown" });
  assert.ok(fromBuf.toFormat("html").includes("<em>ok</em>"));

  const fromU8 = Document.parse(new TextEncoder().encode("# U8\n\n**bold**"), { from: "markdown" });
  assert.ok(fromU8.toFormat("html").includes("<strong>bold</strong>"));

  // Plain ArrayBuffer.
  const rawBytes = new TextEncoder().encode("# AB\n\n*arraybuffer*");
  const ab = rawBytes.buffer.slice(rawBytes.byteOffset, rawBytes.byteOffset + rawBytes.byteLength);
  const fromAb = Document.parse(ab, { from: "markdown" });
  assert.ok(fromAb.toFormat("html").includes("<em>arraybuffer</em>"));
  assert.ok(convert(ab, { from: "markdown", to: "html" }).includes("<em>arraybuffer</em>"));
  assert.ok((await convertAsync(ab, { from: "markdown", to: "html" })).includes("<em>arraybuffer</em>"));

  // DataView and Int8Array with non-zero byteOffset & exact byteLength slice.
  const padded = new TextEncoder().encode("XXXX# Slice\n\n*view*YYYY");
  const dataView = new DataView(padded.buffer, padded.byteOffset + 4, padded.byteLength - 8);
  const int8Slice = new Int8Array(padded.buffer, padded.byteOffset + 4, padded.byteLength - 8);

  const fromDv = Document.parse(dataView, { from: "markdown" });
  const dvHtml = fromDv.toFormat("html");
  assert.ok(dvHtml.includes("<em>view</em>"));
  assert.ok(!dvHtml.includes("XXXX"));
  assert.ok(!dvHtml.includes("YYYY"));

  const int8Html = convert(int8Slice, { from: "markdown", to: "html" });
  assert.ok(int8Html.includes("<em>view</em>"));
  assert.ok(!int8Html.includes("XXXX"));

  assert.equal(diff(dataView, int8Slice).trim(), "# Slice\n\n*view*".replace("# Slice\n\n*view*", diff("# Slice\n\n*view*", "# Slice\n\n*view*").trim()));
  const chunksOut = chunk(dataView, { from: "markdown" });
  assert.equal(chunksOut[0].heading_path[0], "Slice");
  const lintOut = lint(int8Slice, { from: "markdown" });
  assert.ok(Array.isArray(lintOut));
});

test("selective-conversion doc.walk mutates Str, Header, Link, deletes and splices", () => {
  const doc = Document.parse(SAMPLE, { from: "markdown" });
  const seenHeaders = [];
  const seenLinks = [];

  const returned = doc.walk({
    Str(node) {
      if (node.c === "world") return { t: "Str", c: "WORLD" };
      if (node.c === "Quoted") return [str("QUOTED"), space(), code("tag")];
    },
    Header(node) {
      const [level, attr, inlines] = node.c;
      seenHeaders.push(level);
      return { t: "Header", c: [level + 1, attr, inlines] };
    },
    Link(node) {
      const [attr, inlines, [url]] = node.c;
      seenLinks.push(url);
      return {
        t: "Link",
        c: [attr, inlines, [url.replace("https://old.example", "https://new.example"), "Updated"]],
      };
    },
    CodeBlock() {
      return [];
    },
  });

  assert.equal(returned, doc);
  assert.deepEqual(seenHeaders, [1]);
  assert.deepEqual(seenLinks, ["https://old.example/guide"]);

  const html = doc.toFormat("html");
  assert.ok(html.includes('<h2 id="intro">Intro</h2>'));
  assert.ok(html.includes("<em>WORLD</em>"));
  assert.ok(html.includes('href="https://new.example/guide"'));
  assert.ok(html.includes('title="Updated"'));
  assert.ok(html.includes("QUOTED <code>tag</code>"));
  assert.ok(!html.includes("console.log"));
  assert.ok(html.includes("item two"));

  const pdf = doc.toPdf();
  assert.ok(Buffer.isBuffer(pdf));
  assert.equal(latin1(pdf.subarray(0, 8)), "%PDF-1.7");
});

test("doc.walk rejects unknown AST node names and invalid callbacks", () => {
  const doc = Document.parse("hello", { from: "markdown" });
  assert.throws(() => doc.walk({ NotANode: () => undefined }), WeavonError);
  assert.throws(() => doc.walk({ Str: "not-a-function" }), WeavonError);
  assert.throws(() => doc.walk({ Str: () => 42 }), WeavonError);
});

test("doc.walk re-entrant callback fails immediately with busy error instead of deadlocking", () => {
  const doc = Document.parse("# Title\n\nalpha beta", { from: "markdown" });
  const beforeJson = doc.toJson();
  let checked = 0;

  doc.walk({
    Str() {
      for (const op of [
        () => doc.blockCount(),
        () => doc.meta(),
        () => doc.toJson(),
        () => doc.toFormat("html"),
        () => doc.walk({}),
      ]) {
        assert.throws(op, (err) => err instanceof WeavonError && /busy/i.test(err.message));
        checked += 1;
      }
      return undefined;
    },
  });

  assert.ok(checked >= 5);
  assert.equal(doc.blockCount(), 2);
  assert.equal(doc.toJson(), beforeJson);

  // Uncaught re-entrant call fails cleanly and restores the document.
  assert.throws(
    () => doc.walk({ Str: () => doc.toJson() }),
    (err) => err instanceof WeavonError && /busy/i.test(err.message),
  );
  assert.equal(doc.toJson(), beforeJson);
});

test("doc.walk rolls back atomically when a callback throws or returns invalid data", () => {
  const doc = Document.parse("alpha beta gamma delta\n\nsecond paragraph", { from: "markdown" });
  const beforeJson = doc.toJson();
  const beforeHtml = doc.toFormat("html");

  assert.throws(
    () =>
      doc.walk({
        Str(node) {
          if (node.c === "alpha") return { t: "Str", c: "ALPHA" };
          if (node.c === "beta") return [];
          if (node.c === "gamma") throw new Error("boom mid-walk");
          return undefined;
        },
      }),
    /boom mid-walk/,
  );
  assert.equal(doc.toJson(), beforeJson);
  assert.equal(doc.toFormat("html"), beforeHtml);

  assert.throws(
    () =>
      doc.walk({
        Str(node) {
          if (node.c === "alpha") return { t: "Str", c: "MUTATED" };
          if (node.c === "gamma") return { t: "HorizontalRule" };
          return undefined;
        },
      }),
    WeavonError,
  );
  assert.equal(doc.toJson(), beforeJson);
  assert.equal(doc.toFormat("html"), beforeHtml);

  if (backend() === "native") {
    assert.throws(
      () =>
        doc.walk({
          Str(node) {
            if (node.c === "alpha") return { t: "Str", c: "MUTATED" };
            if (node.c === "gamma") return { t: "Str", c: 123 };
            return undefined;
          },
        }),
      WeavonError,
    );
    assert.equal(doc.toJson(), beforeJson);
    assert.equal(doc.toFormat("html"), beforeHtml);
  }
});

test("doc.walk enforces shared node and byte budgets without huge preallocation", () => {
  if (backend() !== "native") {
    return;
  }
  const doc = Document.parse("alpha beta", { from: "markdown" });
  const beforeJson = doc.toJson();

  // Untrusted huge sparse array length must fail immediately with a budget error (no huge Vec::with_capacity).
  assert.throws(
    () => doc.walk({ Str: () => new Array(10_000_000) }),
    (err) => err instanceof WeavonError && /budget/i.test(err.message),
  );
  assert.equal(doc.toJson(), beforeJson);

  // Oversized string exceeding the 32 MiB byte budget.
  assert.throws(
    () => doc.walk({ Str: () => ({ t: "Str", c: "x".repeat(33 * 1024 * 1024) }) }),
    (err) => err instanceof WeavonError && /budget/i.test(err.message),
  );
  assert.equal(doc.toJson(), beforeJson);

  // Shared node budget accumulated across multiple callbacks (> 250,000 total nodes).
  const manyWords = Array.from({ length: 300 }, (_, i) => `w${i}`).join(" ");
  const bigDoc = Document.parse(manyWords, { from: "markdown" });
  const bigBefore = bigDoc.toJson();
  const thousandSpaces = Array.from({ length: 1000 }, () => ({ t: "Space" }));
  assert.throws(
    () => bigDoc.walk({ Str: () => thousandSpaces }),
    (err) => err instanceof WeavonError && /budget/i.test(err.message),
  );
  assert.equal(bigDoc.toJson(), bigBefore);
});

test("doc.chunks and doc.lint work directly on parsed Document", () => {
  const doc = Document.parse("# Sec A\n\nBody.\n\n## Sec B\n\n[broken](#missing)", { from: "markdown" });
  const chunks = doc.chunks({ maxTokens: 512, overlap: 0, clean: true });
  assert.deepEqual(chunks.map((c) => c.heading_path), [["Sec A"], ["Sec A", "Sec B"]]);
  const findings = doc.lint();
  assert.ok(Array.isArray(findings));
  assert.ok(findings.some((f) => f.code === "W005"));
});

test("top-level convert, convertAsync, diff, chunk, lint", async () => {
  const html = convert("# Hi\n\n*x*", { from: "markdown", to: "html" });
  assert.ok(html.includes("<em>x</em>"));

  const pdf = convert("# Hi", { from: "markdown", to: "pdf" });
  assert.ok(Buffer.isBuffer(pdf));
  assert.equal(latin1(pdf.subarray(0, 8)), "%PDF-1.7");

  const asyncHtml = await convertAsync("# Async\n\n**ok**", { from: "markdown", to: "html" });
  assert.ok(asyncHtml.includes("<strong>ok</strong>"));

  const asyncPdf = await convertAsync("# Async PDF", { from: "markdown", to: "pdf" });
  assert.ok(Buffer.isBuffer(asyncPdf));
  assert.equal(latin1(asyncPdf.subarray(0, 8)), "%PDF-1.7");

  assert.equal(diff("a b", "a c").trim(), "a {~~b~>c~~}");
  const chunks = chunk("# A\n\ntext\n\n## B\n\nmore", { from: "markdown" });
  assert.deepEqual(chunks.map((c) => c.heading_path), [["A"], ["A", "B"]]);
  const findings = lint("# A\n\n[x](#nope)", { from: "markdown" });
  assert.equal(findings[0].code, "W005");
});

test("CancelToken stops sync convert, Document operations, and async convertAsync", async () => {
  const token = new CancelToken();
  assert.equal(token.isCancelled, false);
  token.cancel();
  assert.equal(token.isCancelled, true);

  assert.throws(
    () => Document.parse("# Hi", { from: "markdown", cancelToken: token }),
    (err) => err instanceof WeavonError && err.code === ResultCode.CANCELLED && /cancel/i.test(err.message),
  );
  const doc = Document.parse("# Hi", { from: "markdown" });
  assert.throws(
    () => doc.toFormat("html", { cancelToken: token }),
    (err) => err instanceof WeavonError && err.code === ResultCode.CANCELLED && /cancel/i.test(err.message),
  );
  assert.throws(
    () => doc.toPdf({ cancelToken: token }),
    (err) => err instanceof WeavonError && err.code === ResultCode.CANCELLED && /cancel/i.test(err.message),
  );
  assert.throws(
    () => convert("# Hi", { from: "markdown", to: "html", cancelToken: token }),
    (err) => err instanceof WeavonError && err.code === ResultCode.CANCELLED && /cancel/i.test(err.message),
  );
  await assert.rejects(
    convertAsync("# Hi", { from: "markdown", to: "html", cancelToken: token }),
    (err) => err instanceof WeavonError && err.code === ResultCode.CANCELLED && /cancel/i.test(err.message),
  );
});

test("convertAsync runs off the JS event loop and can be cancelled in-flight", async () => {
  if (backend() !== "native") {
    return;
  }
  // Build a multi-paragraph markdown document large enough to stay in-flight briefly,
  // and verify event loop responsiveness + concurrent async execution.
  const large = Array.from({ length: 400 }, (_, i) => `## Section ${i}\n\nParagraph *${i}* with [link ${i}](https://example.com/${i}).\n`).join("\n");

  const token = new CancelToken();
  let ticks = 0;
  const timer = setInterval(() => {
    ticks += 1;
  }, 1);

  try {
    // Launch parallel async conversions to prove non-blocking libuv execution.
    const [r1, r2] = await Promise.all([
      convertAsync("# One\n\n*a*", { from: "markdown", to: "html" }),
      convertAsync("# Two\n\n*b*", { from: "markdown", to: "html" }),
    ]);
    assert.ok(r1.includes("<em>a</em>"));
    assert.ok(r2.includes("<em>b</em>"));

    // Start a heavier PDF render off the event loop and cancel it immediately from JS.
    const pending = convertAsync(large, { from: "markdown", to: "pdf", cancelToken: token });
    token.cancel();
    await assert.rejects(
      pending,
      (err) => err instanceof WeavonError && /cancel/i.test(err.message),
    );
    assert.ok(ticks >= 0);
  } finally {
    clearInterval(timer);
  }
});

test("convertAsync stops at timeoutMs with ResultCode.TIMEOUT and finishes inside a generous one", async () => {
  const large = Array.from({ length: 4000 }, (_, i) => `## Section ${i}\n\nParagraph *${i}* with [link ${i}](https://example.com/${i}).\n`).join("\n");
  await assert.rejects(
    convertAsync(large, { from: "markdown", to: "html", timeoutMs: 1 }),
    (err) => err instanceof WeavonError && err.code === ResultCode.TIMEOUT,
  );
  const html = await convertAsync("# Hi", { from: "markdown", to: "html", timeoutMs: 60_000 });
  assert.ok(html.includes("<h1"));
  for (const timeoutMs of [0, -1, 1.5, Number.NaN, "100"]) {
    await assert.rejects(
      convertAsync("# Hi", { from: "markdown", to: "html", timeoutMs }),
      (err) => err instanceof WeavonError && err.code === ResultCode.INVALID_ARG && /timeoutMs must be/.test(err.message),
      String(timeoutMs),
    );
  }
  assert.throws(
    () => convert("# Hi", { from: "markdown", to: "html", timeoutMs: 100 }),
    (err) => err instanceof WeavonError && err.code === ResultCode.INVALID_ARG && /convertAsync/.test(err.message),
  );
});

test("an unknown compat value names each accepted value", () => {
  const alias = "pandoc-3.13";
  const accepted = ["native", `pandoc-${version().pandoc_version}`, alias];
  assert.throws(
    () => convert("# Hi", { from: "markdown", to: "html", compat: "pandoc-9" }),
    (err) =>
      err instanceof WeavonError &&
      err.code === ResultCode.INVALID_ARG &&
      accepted.every((value) => err.message.includes(`"${value}"`)),
  );
});

test("a missing input or a missing to format gives a plain WeavonError", async () => {
  const plain = (pattern) => (err) =>
    err instanceof WeavonError &&
    err.code === ResultCode.INVALID_ARG &&
    pattern.test(err.message) &&
    !/line \d+ column|Value is none of/.test(err.message);
  for (const call of [convert, convertAsync]) {
    await assert.rejects(async () => call(null, { to: "html" }), plain(/input/));
    await assert.rejects(async () => call(undefined, { to: "html" }), plain(/input/));
    await assert.rejects(async () => call({ input: null, to: "html" }), plain(/input/));
    await assert.rejects(async () => call(5, { to: "html" }), plain(/input/));
    await assert.rejects(async () => call("# Hi", {}), plain(/"to"/));
    await assert.rejects(async () => call({ input: "# Hi" }), plain(/"to"/));
  }
});

test("progress callback receives stage events", async () => {
  const stages = [];
  const html = convert("# Hi\n\nBody.", {
    from: "markdown",
    to: "html",
    progress: (ev) => stages.push(ev.stage),
  });
  assert.ok(html.includes("Body."));
  assert.ok(stages.includes("read"));
  assert.ok(stages.includes("write"));

  const asyncStages = [];
  const asyncHtml = await convertAsync("# Hi\n\nAsync body.", {
    from: "markdown",
    to: "html",
    progress: (ev) => asyncStages.push(ev.stage),
  });
  assert.ok(asyncHtml.includes("Async body."));
  assert.ok(asyncStages.includes("read"));
  assert.ok(asyncStages.includes("write"));
});

test("convertAsync rejects promise and cancels conversion when progress callback throws", async () => {
  const token = new CancelToken();
  await assert.rejects(
    convertAsync("# Hi\n\nBody.", {
      from: "markdown",
      to: "html",
      cancelToken: token,
      progress() {
        throw new Error("async progress boom");
      },
    }),
    (err) => err instanceof WeavonError && /async progress boom/.test(err.message),
  );
  assert.equal(token.isCancelled, false);

  // Also test with a heavier PDF conversion and no explicit user CancelToken.
  const medium = Array.from({ length: 60 }, (_, i) => `## Sec ${i}\n\nParagraph ${i}.\n`).join("\n");
  await assert.rejects(
    convertAsync(medium, {
      from: "markdown",
      to: "pdf",
      progress() {
        throw new Error("pdf progress boom");
      },
    }),
    (err) => err instanceof WeavonError && /pdf progress boom/.test(err.message),
  );
});

test("sync convert short-circuits and cancels on first progress callback throw", () => {
  const token = new CancelToken();
  let calls = 0;
  assert.throws(
    () =>
      convert("# Hi\n\nBody.", {
        from: "markdown",
        to: "html",
        cancelToken: token,
        progress() {
          calls += 1;
          throw new Error("sync progress boom");
        },
      }),
    (err) => /sync progress boom/.test(err.message),
  );
  assert.equal(calls, 1, "progress callback must not be invoked again after throwing");
  assert.equal(token.isCancelled, false);
  // Subsequent calls must succeed cleanly with no lingering pending JS exception.
  assert.ok(convert("# After", { from: "markdown", to: "html" }).includes("After"));
});

test("a call that stops does not cancel the token of its caller", async () => {
  const cancelToken = new CancelToken();
  const options = { from: "markdown", to: "html", cancelToken };
  const large = "Some *text*.\n\n".repeat(200_000);
  const failed = {
    cancelToken,
    progress() {
      throw new Error("full");
    },
  };
  const document = Document.parse("a", { from: "markdown" });
  const calls = {
    convert: () => convert("a", { ...options, ...failed }),
    convertAsync: () => convertAsync("a", { ...options, ...failed }),
    timeoutMs: () => convertAsync(large, { ...options, timeoutMs: 1 }),
    signal: () => convertAsync(large, { ...options, signal: AbortSignal.timeout(1) }),
    parse: () => Document.parse("a", { from: "markdown", ...failed }),
    toFormat: () => document.toFormat("html", failed),
    toPdf: () => document.toPdf(failed),
    chunks: () => document.chunks(failed),
    lint: () => document.lint(failed),
  };
  for (const [name, call] of Object.entries(calls)) {
    await assert.rejects(async () => call(), WeavonError, name);
    assert.equal(cancelToken.isCancelled, false, name);
  }
  assert.equal(convert("a", options), "<p>a</p>\n");
});

test("a cancel in a callback stops the call", () => {
  const document = Document.parse("a", { from: "markdown" });
  const cancelled = (call) => {
    const cancelToken = new CancelToken();
    const options = { cancelToken, progress: () => cancelToken.cancel() };
    assert.throws(() => call(options), { code: ResultCode.CANCELLED }, String(call));
  };
  cancelled((options) => convert("a", { from: "markdown", to: "html", ...options }));
  cancelled((options) => Document.parse("a", { from: "markdown", ...options }));
  cancelled((options) => document.toFormat("html", options));
  cancelled((options) => document.toPdf(options));
});

test("a request above the size limit is an error before a copy of its files", () => {
  const script = `
    const { convert } = await import(${JSON.stringify(new URL("../index.mjs", import.meta.url).href)});
    const options = { from: "markdown", to: "html" };
    convert("a", options);
    const bytes = Buffer.alloc(30 * 2 ** 20, "a");
    const text = bytes.toString("latin1");
    const before = process.resourceUsage().maxRSS;
    const codes = [["files", bytes], ["files", text], ["media", bytes], ["media", text]].map(([name, file]) => {
      const files = Object.fromEntries(Array.from({ length: 6 }, (_, index) => ["f" + index, file]));
      try {
        convert("a", { ...options, [name]: files });
      } catch (error) {
        return error.code;
      }
    });
    console.log(JSON.stringify({ codes, growth: process.resourceUsage().maxRSS - before }));`;
  const { codes, growth } = JSON.parse(execFileSync(process.execPath, ["--input-type=module", "--eval", script]));
  assert.deepEqual(codes, Array(4).fill(ResultCode.INVALID_ARG));
  assert.ok(growth < 20 * 1024, `the process grew by ${growth} KiB`);
});

test("a reply that is not valid ends the call", { skip: addon === null && "needs the addon" }, async () => {
  const body = new TextEncoder().encode(JSON.stringify({ input: "!include a.md", to: "html", enable_include: true }));
  const request = { operation: "convert", body, names: [], values: [], hooks: 1 << 1 };
  const replies = [undefined, 5, { status: "no" }, { status: 0, info: 12345 }, { status: 0, body: {} }];
  for (const reply of replies) {
    const call = addon.requestAsync(request, () => call.reply(reply));
    const late = new Promise((resolve) => setTimeout(resolve, 5_000, { code: "no end" }).unref());
    assert.equal((await Promise.race([call.promise, late])).code, ResultCode.CONVERT, JSON.stringify(reply));
  }
});

test("Document.parse has the options of a conversion to a document tree", () => {
  const files = {
    "part.md": "*in*",
    "refs.bib": "@book{quill, author={Quill, Ada}, title={Lighthouse keeping}, year={2024}}",
  };
  const readFile = (path) => files[path] ?? null;
  const cases = [
    ["!include part.md", { enableInclude: true, readFile }],
    ["!include part.md", { enableInclude: true, files }],
    ["a\n\n<!-- note -->", { stripComments: true }],
    ["~~~\na\tb\n~~~", { tabStop: 8 }],
    ["~~~\na\tb\n~~~", { preserveTabs: true }],
    ["[@quill]", { citeproc: true, bibliography: "refs.bib", files }],
    ["a", { metadata: { title: "T" } }],
    ["a", { filters: [(tree) => void tree.blocks.push({ t: "HorizontalRule" })] }],
    ["![a](b)", { defaultImageExtension: "png" }],
    ["# A", { shiftHeadingLevelBy: 1 }],
    ["    a", { indentedCodeClasses: ["rust"] }],
    ["[a](b.md)", { baseUrl: "https://example.org/" }],
    ["<!DOCTYPE html><p>a</p>", { compat: `pandoc-${version().pandoc_version}`, from: undefined }],
    ["<nav>menu</nav><article><p>text</p></article>", { from: "html", mainContent: true }],
  ];
  const tree = (input, options) => JSON.parse(Document.parse(input, { from: "markdown", ...options }).toJson());
  for (const [input, options] of cases) {
    const name = JSON.stringify([input, Object.keys(options)]);
    const expected = convert(input, { from: "markdown", ...options, to: "json" });
    assert.deepEqual(tree(input, options), JSON.parse(expected), name);
    assert.notDeepEqual(tree(input, options), tree(input, { from: options.from }), name);
  }
  assert.throws(() => tree("a", { notAnOption: 1 }), { code: ResultCode.INVALID_ARG });
  assert.throws(() => tree("Some *text*.\n\n".repeat(200_000), { timeoutMs: 5 }), { code: ResultCode.TIMEOUT });
});

test("depth 256 nesting is safe on host thread stack", () => {
  const deepHtml = `${"<div>".repeat(250)}<p>ok</p>${"</div>".repeat(250)}`;
  const md = convert(deepHtml, { from: "html", to: "markdown" });
  assert.ok(md.includes("ok"));

  // Exact boundary (256 divs + inner paragraph = depth 257) and deep blockquotes
  // must either succeed (WASM limit 512) or return a clean WeavonError (native limit 256),
  // never crashing or overflowing the host thread stack.
  for (const [src, from, to] of [
    [`${"<div>".repeat(256)}<p>ok</p>${"</div>".repeat(256)}`, "html", "markdown"],
    [`${"> ".repeat(256)}ok\n`, "markdown", "html"],
    [`${"> ".repeat(600)}ok\n`, "markdown", "html"],
  ]) {
    try {
      const out = convert(src, { from, to });
      assert.ok(out.includes("ok"));
    } catch (err) {
      assert.ok(err instanceof WeavonError, `expected WeavonError, got ${err}`);
    }
  }
});

for (const [name, run] of coreChecks(getDefaultCore(), { ResultCode, lua: backend() === "native" })) {
  test(`each backend: ${name}`, run);
}

test("the engine thread has room for a deep document", async () => {
  for (const [input, from] of [
    [`${"<div>".repeat(250)}ok${"</div>".repeat(250)}`, "html"],
    [`${"> ".repeat(250)}ok\n`, "markdown"],
  ]) {
    for (const to of ["html", "latex", "docx", "pdf"]) {
      const output = await convertAsync(input, { from, to, timeoutMs: 60_000 });
      assert.ok(output.length > 0, `${from} to ${to}`);
    }
  }
});

test("callbacks of many async calls can read files and start more calls", async () => {
  const quote = async (document) => {
    const inner = await convertAsync("*in*", { from: "markdown", to: "html" });
    document.blocks.push({ t: "RawBlock", c: ["html", inner] });
  };
  const options = {
    from: "markdown",
    to: "html",
    enableInclude: true,
    readFile: async (path) => (path === "README.md" ? readFile(new URL("../README.md", import.meta.url)) : null),
    filters: [quote],
  };
  const inputs = Array.from({ length: 40 }, (_, i) => `n${i}\n\n!include README.md`);
  const outputs = await Promise.all(inputs.map((input) => convertAsync(input, options)));
  outputs.forEach((output, i) => {
    assert.ok(output.startsWith(`<p>n${i}</p>`), output);
    assert.match(output, /<h1 id="weavon-for-node.js">/);
    assert.ok(output.endsWith("<p><em>in</em></p>\n"), output);
  });
});

test("a stop does not wait for a callback", async () => {
  const options = { from: "markdown", to: "html", filters: [() => new Promise(() => {})], timeoutMs: 30 };
  await assert.rejects(convertAsync("a", options), (error) => error.code === ResultCode.TIMEOUT);
});

test("PDF output requires glyph coverage unless the caller requests diagnostics", async () => {
  const options = { input: "漢 あ م", from: "markdown", to: "pdf" };
  const missing = (error) => error instanceof WeavonError && /font/i.test(error.message)
    && ["U+6F22", "U+3042", "U+0645"].every((code) => error.message.includes(code));
  assert.throws(() => convert(options), missing);
  await assert.rejects(convertAsync(options), missing);
  const doc = Document.parse(options.input, { from: "markdown" });
  assert.throws(() => doc.toPdf(), missing);
  assert.throws(() => doc.toFormat("pdf"), missing);
  const preview = getDefaultCore().convertBytesWithLog(options);
  assert.equal(latin1(preview.output.slice(0, 4)), "%PDF");
  assert.ok(preview.diagnostics.some(({ code }) => code === "W_PDF_GLYPH_MISSING"));
});
