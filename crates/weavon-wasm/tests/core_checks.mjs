import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const samples = JSON.parse(readFileSync(new URL("./formats/samples.json", import.meta.url)));
const repository = new URL("../../../", import.meta.url);

// A filter that changes each `~` of the document to `*`:
//
//   (module
//     (memory (export "memory") 64)
//     (func (export "weavon_filter_alloc") (param i32) (result i32) (i32.const 1024))
//     (func (export "weavon_filter_run") (param i32 i32) (result i64) (local i32)
//       (block (loop
//         (br_if 1 (i32.ge_u (local.get 2) (local.get 1)))
//         (if (i32.eq (i32.load8_u (i32.add (local.get 0) (local.get 2))) (i32.const 126))
//           (then (i32.store8 (i32.add (local.get 0) (local.get 2)) (i32.const 42))))
//         (local.set 2 (i32.add (local.get 2) (i32.const 1)))
//         (br 0)))
//       (i64.or (i64.shl (i64.extend_i32_u (local.get 0)) (i64.const 32))
//               (i64.extend_i32_u (local.get 1)))))
const WASM_FILTER = Buffer.from(
  "AGFzbQEAAAABDAJgAX8Bf2ACf38BfgMDAgABBQMBAEAHNAMGbWVtb3J5AgATd2Vhdm9uX2ZpbHRlcl9hbGxvYwAAEXdlYXZvbl9maWx0ZXJfcnVuAAEKRQIFAEGACAs9AQF/AkADQCACIAFPDQEgACACai0AAEH+AEYEQCAAIAJqQSo6AAALIAJBAWohAgwACwsgAK1CIIYgAa2ECw==",
  "base64",
);

const PNG = Buffer.from(
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==",
  "base64",
);

const BIBLIOGRAPHY = "@book{quill2024,\n title={Lighthouse keeping},\n author={Quill, Ada},\n year={2024}\n}\n";

const upper = (document) => {
  document.blocks[0].c[0].c = document.blocks[0].c[0].c.toUpperCase();
  return document;
};

async function failure(run) {
  try {
    await run();
  } catch (error) {
    assert.equal(error.name, "WeavonError", String(error.stack));
    return error;
  }
  throw new assert.AssertionError({ message: "expected a WeavonError" });
}

async function settled(promise) {
  let timer;
  const late = new Promise((_, reject) => {
    timer = setTimeout(() => reject(new Error("the call did not end")), 10_000);
  });
  try {
    return await Promise.race([promise, late]);
  } finally {
    clearTimeout(timer);
  }
}

function largeMarkdown(bytes) {
  const part = "## Part\n\nSome *text* with `code`, [a link](#p) and **more** text.\n\n- one\n- two\n\n";
  return part.repeat(Math.ceil(bytes / part.length));
}

export function coreChecks(core, { ResultCode, lua }) {
  const { features } = core.version();
  const has = (feature) => features.includes(feature) || features.includes("all-formats");
  const checks = [];
  const check = (name, run) => checks.push([name, run]);

  check("each listed format converts", () => {
    const { input, output } = core.formats();
    assert.ok(input.includes("markdown") && output.includes("html"));
    const written = new Map();
    for (const to of output) {
      const bytes = Buffer.from(core.convertBytes({ input: samples.document, from: "markdown", to, standalone: true }));
      const isPackage = bytes.subarray(0, 2).equals(Buffer.from("PK"));
      assert.ok(isPackage || /lighthouse/i.test(bytes.toString("latin1")), `${to} has no text`);
      written.set(to, bytes);
    }
    for (const from of input) {
      const known = samples.inputs[from] ?? written.get(from);
      const file = samples.files[from];
      const data = known ?? (file && readFileSync(new URL(file, repository)));
      assert.ok(data, `samples.json has no input for ${from}`);
      const json = core.convert({ input: data, from, to: "json" });
      assert.match(json, known ? /lighthouse/i : /"Str"/, `${from} gives no text`);
    }
    const compat = core.formats({ compat: `pandoc-${core.version().pandoc_version}` });
    assert.ok(!compat.output.includes("pdf") && compat.output.every((name) => output.includes(name)));
  });

  check("an unknown format is an error", async () => {
    for (const options of [{ from: "nope", to: "html" }, { from: "markdown", to: "nope" }]) {
      const error = await failure(() => core.convert({ input: "a", ...options }));
      assert.equal(error.code, ResultCode.CONVERT);
      assert.match(error.message, /nope/);
    }
  });

  check("a template and its partial give the output", () => {
    const output = core.convert({
      input: "---\ntitle: T\n---\n\nbody",
      from: "markdown",
      to: "html",
      template: "<t>$title$</t>\n${part()}\n$body$\n",
      templateName: "templates/page.html",
      files: { "templates/part.html": "<x>$lang$</x>" },
      variables: { lang: "en" },
    });
    assert.equal(output, "<t>T</t>\n<x>en</x><p>body</p>\n");
  });

  check("readFile gives the files that the conversion asks for", async () => {
    const asked = [];
    const readFile = (path) => {
      asked.push(path);
      return path === "part.md" ? "From *part*." : null;
    };
    const options = { input: "!include part.md", from: "markdown", to: "html", enableInclude: true };
    assert.equal(core.convert({ ...options, readFile }), "<p>From <em>part</em>.</p>\n");
    assert.ok(asked.includes("part.md"));
    const later = await core.convertAsync({ ...options, readFile: async (path) => readFile(path) });
    assert.equal(later, "<p>From <em>part</em>.</p>\n");
    const error = await failure(() => core.convert({ ...options, readFile: async () => "a" }));
    assert.match(error.message, /ends in Async/);
  });

  check("a file path with a NUL character is an error", async () => {
    const reference = { "\0reference": Buffer.from("x") };
    for (const options of [{ files: reference }, { media: reference }, { files: reference, referenceDoc: "x" }]) {
      const error = await failure(() => core.convert({ input: "a", from: "markdown", to: "html", ...options }));
      assert.equal(error.code, ResultCode.INVALID_ARG);
      assert.match(error.message, /path/);
    }
  });

  check("a callback can throw each type of value", async () => {
    const options = { input: "!include part.md", from: "markdown", to: "html", enableInclude: true };
    for (const thrown of [Object.create(null), Object.assign(new Error("x"), { message: 5 }), Symbol("s"), undefined]) {
      const readFile = () => {
        throw thrown;
      };
      for (const run of [() => core.convert({ ...options, readFile }), () => core.convertAsync({ ...options, readFile })]) {
        const error = await failure(() => settled(run()));
        assert.equal(error.code, ResultCode.CONVERT);
        assert.match(error.message, /part\.md/);
      }
    }
  });

  check("function filters change the document in order", async () => {
    const seen = [];
    const mark = (document, { index, to }) => {
      seen.push([index, to]);
      document.blocks.push({ t: "Para", c: [{ t: "Str", c: `f${index}` }] });
    };
    const options = { input: "one", from: "markdown", to: "html" };
    assert.equal(core.convert({ ...options, filters: [mark, upper, mark] }), "<p>ONE</p>\n<p>f0</p>\n<p>f2</p>\n");
    assert.deepEqual(seen, [[0, "html"], [2, "html"]]);
    const later = await core.convertAsync({ ...options, filters: [async (document) => upper(document), mark] });
    assert.equal(later, "<p>ONE</p>\n<p>f1</p>\n");
    const error = await failure(() =>
      core.convert({
        ...options,
        filters: [
          function broken() {
            throw new TypeError("no blocks");
          },
        ],
      }),
    );
    assert.equal(error.code, ResultCode.CONVERT);
    assert.match(error.message, /broken.*no blocks/s);
    assert.ok(error.cause instanceof TypeError);
  });

  check("a WebAssembly filter changes the document", () => {
    const options = { input: "a \\~ b", from: "markdown", to: "html" };
    assert.equal(core.convert({ ...options, filters: [{ wasm: WASM_FILTER }] }), "<p>a * b</p>\n");
  });

  check("a Lua filter runs or gives a clear error", async () => {
    const options = {
      input: "*one*",
      from: "markdown",
      to: "html",
      filters: [{ lua: "function Emph(e) return pandoc.Strong(e.content) end" }],
    };
    if (lua) {
      assert.equal(core.convert(options), "<p><strong>one</strong></p>\n");
      const error = await failure(() => core.convert({ ...options, filters: [{ lua: "os.execute('true')", name: "x.lua" }] }));
      assert.match(error.message, /x\.lua/);
    } else {
      const error = await failure(() => core.convert(options));
      assert.equal(error.code, ResultCode.INVALID_ARG);
      assert.match(error.message, /host filter or a wasm filter/);
    }
  });

  check("progress reports each stage, and an error in it stops the call", async () => {
    const stages = [];
    const options = { input: "one", from: "markdown", to: "html", filters: [upper] };
    core.convert({ ...options, progress: ({ stage, message }) => stages.push(message ? `${stage}:${message}` : stage) });
    assert.deepEqual(stages, ["read", "filter:upper", "write"]);
    const error = await failure(() =>
      core.convert({
        ...options,
        progress: () => {
          throw new Error("full");
        },
      }),
    );
    assert.equal(error.code, ResultCode.CONVERT);
    assert.equal(error.message, "progress callback failed: full");
  });

  check("timeoutMs stops a synchronous call", async () => {
    const input = largeMarkdown(4_000_000);
    const error = await failure(() => core.convert({ input, from: "markdown", to: "json", timeoutMs: 20 }));
    assert.equal(error.code, ResultCode.TIMEOUT);
    assert.equal(core.convert({ input: "*ok*", to: "html" }), "<p><em>ok</em></p>\n");
  });

  check("a cancelled token stops the call", async () => {
    const token = { isCancelled: true };
    const error = await failure(() => core.convert({ input: "a", to: "html", cancelToken: token }));
    assert.equal(error.code, ResultCode.CANCELLED);
  });

  check("edit changes one text and returns a receipt", async () => {
    const input = "# T\n\nold text\n\nmore old text\n";
    const edited = core.edit({ input, from: "markdown", source: "n.md", address: "b2", old: "old", new: "new" });
    assert.equal(edited.output, "# T\n\nnew text\n\nmore old text\n");
    assert.deepEqual(edited.receipt.changes.map((change) => change.address), ["n.md#b2"]);
    const all = core.edit({ input, from: "markdown", old: "old", new: "new", replaceAll: true });
    assert.equal(all.receipt.changes.length, 2);
    const many = await failure(() => core.edit({ input, from: "markdown", old: "old", new: "new" }));
    assert.equal(many.code, ResultCode.INVALID_ARG);
    assert.match(many.message, /2 times/);
    const stale = await failure(() => core.edit({ input, from: "markdown", old: "T", new: "U", expectSha256: "0".repeat(64) }));
    assert.equal(stale.code, ResultCode.CONVERT);
  });

  check("read does the same as extract", () => {
    const options = { input: "# T\n\ntext\n", from: "markdown", address: "b2" };
    assert.deepEqual(core.read(options), core.extract(options));
    assert.equal(core.read(options).text.trim(), "text");
  });

  check("errors do not change later calls", async () => {
    const bad = [
      { input: "a", to: "nope" },
      { input: new Uint8Array([0x50, 0x4b, 3, 4, 0xff, 0xff]), from: "docx", to: "html" },
      { input: new Uint8Array([0xff, 0xfe, 0x00]), from: "markdown", to: "html" },
      { input: "{", from: "json", to: "html" },
      { input: "a", to: "html", template: "$if(" },
      { input: "a", to: "html", filters: [{ wasm: new Uint8Array([0, 1, 2]) }] },
      { input: "a", to: "html", notAnOption: 1 },
    ];
    const good = () => core.convert({ input: samples.document, from: "markdown", to: "html", standalone: true });
    const expected = good();
    for (let round = 0; round < 3; round += 1) {
      for (const options of bad) {
        await failure(() => core.convert(options));
        assert.equal(good(), expected);
      }
    }
  });

  if (has("academic")) {
    check("citeproc reads the bibliography and the style", async () => {
      const options = { input: "See [@quill2024].", from: "markdown", to: "plain" };
      const inMemory = core.convert({
        ...options,
        citeproc: true,
        bibliography: "refs.bib",
        files: { "refs.bib": BIBLIOGRAPHY },
      });
      assert.match(inMemory, /See \(Quill 2024\)\.[^]*Lighthouse Keeping/);
      const readFile = (path) => (path === "refs.bib" ? BIBLIOGRAPHY : undefined);
      assert.equal(core.convert({ ...options, filters: ["citeproc"], bibliography: ["refs.bib"], readFile }), inMemory);
      const missing = await failure(() => core.convert({ ...options, citeproc: true, bibliography: "none.bib" }));
      assert.match(missing.message, /none\.bib/);
    });
  }

  if (has("all-formats")) {
    check("fetch does not give the files to an include of the document", () => {
      const asked = [];
      const readFile = (path) => void asked.push(path);
      const options = { input: '#+INCLUDE: "note.txt"\n', from: "org", to: "html", files: { "note.txt": "harbour" }, readFile };
      const expected = core.convert(options);
      assert.doesNotMatch(expected, /harbour/);
      assert.equal(core.convert({ ...options, fetch: () => null }), expected);
      assert.deepEqual(asked, []);
    });
  }

  if (has("pdf")) {
    check("fetch gives a remote image to a PDF", async () => {
      const options = { input: "![a](https://example.org/a.png)", from: "markdown", to: "pdf" };
      const image = (bytes) => Buffer.from(bytes).includes("/Subtype /Image");
      assert.equal(image(core.convertBytes(options)), false);
      const fetch = () => ({ body: PNG, contentType: "image/png" });
      assert.equal(image(core.convertBytes({ ...options, fetch })), true);
      const { output, diagnostics } = core.convertWithLog({ ...options, fetch: () => null });
      assert.equal(image(output), false);
      assert.match(diagnostics[0].message, /the callback gave no data/);
    });
  }

  if (has("office")) {
    check("a fetch result of a wrong type gives no image", async () => {
      const options = { input: "![a](https://example.org/a.png)", from: "markdown", to: "docx" };
      const expected = core.convertBytes(options);
      for (const value of [{ body: PNG, contentType: 12345 }, { body: 5 }, { contentType: "image/png" }, 5]) {
        const fetch = () => value;
        assert.deepEqual(core.convertBytes({ ...options, fetch }), expected);
        assert.deepEqual(await settled(core.convertBytesAsync({ ...options, fetch })), expected);
      }
    });

    check("fetch gives a remote image, and no callback gives no access", async () => {
      const options = { input: "![a](https://example.org/a.png)", from: "markdown", to: "docx" };
      const media = (bytes) => Buffer.from(bytes).includes("word/media/");
      assert.equal(media(core.convertBytes(options)), false);
      const asked = [];
      const fetch = (url) => {
        asked.push(url);
        return { body: PNG, contentType: "image/png" };
      };
      const expected = core.convertBytes({ ...options, fetch });
      assert.ok(media(expected));
      assert.deepEqual([...new Set(asked)], ["https://example.org/a.png"]);
      const response = async () => new Response(PNG, { headers: { "content-type": "image/png" } });
      assert.deepEqual(await core.convertBytesAsync({ ...options, fetch: response }), expected);
    });

    check("referenceDoc gives the styles", () => {
      const referenceDoc = readFileSync(new URL("conformance/fixtures/writer-baseline/reference.docx", repository));
      const options = { input: "# T", from: "markdown", to: "docx" };
      assert.notDeepEqual(core.convertBytes({ ...options, referenceDoc }), core.convertBytes(options));
    });

    check("edit makes a tracked change in a DOCX package", () => {
      const input = core.convertBytes({ input: "The old text.", from: "markdown", to: "docx" });
      const { output, receipt } = core.edit({
        input,
        old: "old",
        new: "new",
        trackChanges: { author: "Ada", date: "2024-05-01T00:00:00Z" },
      });
      assert.equal(receipt.changes.length, 1);
      const text = (trackChanges) => core.convert({ input: output, from: "docx", to: "plain", trackChanges });
      assert.equal(text("accept"), "The new text.\n");
      assert.equal(text("reject"), "The old text.\n");
    });

    check("diff compares binary documents", () => {
      const docx = (input) => core.convertBytes({ input, from: "markdown", to: "docx" });
      const marked = core.diff({ old: docx("The old text."), new: docx("The new text."), to: "criticmarkup" });
      assert.match(marked, /\{--old--\}|\{~~old~>new~~\}/);
    });
  }

  return checks;
}
