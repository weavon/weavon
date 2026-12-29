"use strict";

const assert = require("node:assert/strict");
const bridge = require("./bridge.js");

async function exercise(engine) {
  const doc = { input: "# Sage\n\n### Oak", from: "markdown" };
  const html = await engine.convert({ ...doc, to: "html" });
  assert.match(html, /<h1[^>]*>Sage<\/h1>/);
  assert.match(await engine.convert({ ...doc, to: "markdown" }), /### Oak/);
  const tree = JSON.parse(await engine.convert({ ...doc, to: "json" }));
  assert.equal(tree.blocks[0].t, "Header");
  const diff = await engine.diff({ old: "old", new: "new", from: doc.from });
  assert.match(diff, /<del[^>]*>old<\/del>/);
  assert.match(diff, /<ins[^>]*>new<\/ins>/);
  const [finding] = await engine.lint(doc);
  assert.equal(finding.code, "W001");
  assert.equal(finding.location.start_line, 3);
  const chunks = await engine.chunk({ ...doc, maxTokens: 64 });
  assert.deepEqual(chunks[1].heading_path, ["Sage", "Oak"]);
}

async function test() {
  const file = new URL("file:///index.html");
  await assert.rejects(bridge.connect("offline", file), /bundle/);
  globalThis.location = new URL("http://127.0.0.1:3030/");
  await assert.rejects(bridge.server("http://127.0.0.1:4040/"), /same origin/);
  delete globalThis.location;
  const mock = bridge.offline({
    version: () => ({ version: "local", features: ["markdown"] }),
    convert: ({ input }) => input.toUpperCase(),
    convertBytes: () => new Uint8Array([0, 255]),
    sniffFormat: bytes => bytes[0] === 37 ? "pdf" : null,
    diff: options => options,
    lint: options => options,
    chunk: options => options,
  });
  assert.equal(mock.sniff([37]), "pdf");
  assert.equal(mock.convert({ input: "hi", to: "plain" }), "HI");
  assert.deepEqual(mock.convert({ to: "pdf" }), new Uint8Array([0, 255]));
  assert.equal(mock.diff({}).to, "html");
  assert.equal(mock.lint({}).format, "json");
  assert.deepEqual(mock.chunk({ maxTokens: 50 }), { maxTokens: 50, overlapTokens: 0 });

  if (process.argv[2] === "wasm") {
    require(process.argv[3]);
    const engine = await bridge.connect("offline", file);
    assert.equal(engine.sniff("ordinary text"), null);
    await exercise(engine);
  } else if (process.argv[2] === "server") {
    const engine = await bridge.connect("server", new URL(process.argv[3]));
    await exercise(engine);
    const pdf = await engine.convert({ input: "Hello", from: "markdown", to: "pdf" });
    assert.equal(Buffer.from(pdf.slice(0, 5)).toString(), "%PDF-");
    await assert.rejects(engine.convert({ input: "", from: "unknown", to: "html" }), /unknown/i);
  }
}

test().catch(error => { console.error(error); process.exitCode = 1; });

const frame = require("./frame.js");

function verifyFrames() {
  const header = Buffer.from(JSON.stringify({ protocol: "editor.v1", label: "二" }));
  const good = Buffer.concat([Buffer.alloc(12), header, Buffer.from([0, 255])]);
  good.writeUInt32LE(header.length);
  good.writeBigUInt64LE(2n, 4);
  assert.equal(frame(good).header.label, "二");
  assert.deepEqual([...frame(good).body], [0, 255]);
  for (const length of [0, 1, 11, 12, good.length - 1]) assert.throws(() => frame(good.subarray(0, length)));
  assert.throws(() => frame(Buffer.concat([good, Buffer.alloc(1)])));
  for (const size of [0, 4097, 0xffffffff]) {
    const bad = Buffer.from(good);
    bad.writeUInt32LE(size);
    assert.throws(() => frame(bad));
  }
  const full = Buffer.alloc(12 + 4096, 32);
  full.writeUInt32LE(4096);
  full.writeBigUInt64LE(0n, 4);
  header.copy(full, 12);
  assert.equal(frame(full).body.length, 0);
  const overflow = Buffer.from(good);
  overflow.writeBigUInt64LE(0xffffffffffffffffn, 4);
  assert.throws(() => frame(overflow));
  const invalid = Buffer.from(good);
  invalid[14] = 0xff;
  assert.throws(() => frame(invalid));
  const large = Buffer.alloc((32 << 20) + 1);
  good.copy(large);
  large.writeBigUInt64LE(BigInt(large.length - 12 - header.length), 4);
  assert.throws(() => frame(large));
}

verifyFrames();

async function verifyOfflineServiceWorker() {
  const fs = require("node:fs");
  const path = require("node:path");
  const vm = require("node:vm");
  const source = fs.readFileSync(path.join(__dirname, "offline.js"), "utf8").replace("BUILD", '"test-build"');
  const cached = new Map();
  const cache = {
    async addAll(requests) {
      for (const req of requests) {
        const href = new URL(req.url, "https://editor.test/offline.js").href;
        cached.set(href, { ok: true, redirected: false, url: href });
      }
    },
    async match(key) {
      const href = typeof key === "string" ? key : key.url;
      return cached.get(href);
    },
  };
  const self = {
    location: new URL("https://editor.test/offline.js"),
    registration: { scope: "https://editor.test/" },
    skipWaiting: async () => {},
    clients: { claim: async () => {} },
  };
  const sandbox = {
    self,
    URL,
    Set,
    Request: class { constructor(url, init) { this.url = url; this.init = init; } },
    caches: {
      open: async () => cache,
      keys: async () => [],
      delete: async () => true,
    },
  };
  vm.runInNewContext(source, sandbox);
  let pending;
  self.oninstall({ waitUntil(p) { pending = p; } });
  await pending;
  assert.equal(cached.has("https://editor.test/"), true);
  assert.equal(cached.has("https://editor.test/index.html"), false);
  let responsePromise;
  self.onfetch({
    request: { method: "GET", url: "https://editor.test/index.html" },
    respondWith(p) { responsePromise = p; },
  });
  const reply = await responsePromise;
  assert.deepEqual(reply, { ok: true, redirected: false, url: "https://editor.test/" });
}

verifyOfflineServiceWorker().catch(error => { console.error(error); process.exitCode = 1; });
