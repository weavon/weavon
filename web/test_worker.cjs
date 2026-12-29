"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const frame = require("./frame.js");
const { pathToFileURL } = require("node:url");
const directory = path.resolve(process.argv[2]);

function transfer(payload, list) {
  assert.ok(list.length > 0);
  const reply = structuredClone(payload, { transfer: list });
  for (const buffer of list) assert.equal(buffer.byteLength, 0);
  return reply;
}

async function check() {
  const api = await import(pathToFileURL(path.resolve(__dirname, "../crates/weavon-wasm/js/weavon.mjs")));
  const port = { postMessage(payload, list) { this.reply = transfer(payload, list); } };
  api.serveWorker(port);
  require(path.join(directory, "weavon.local.js"));
  const wasm = await loadWeavon();
  port.onmessage({ data: { module: wasm.module } });
  for (const operation of ["version", "unknown", "version"]) {
    port.onmessage({ data: { operation, hooks: 0, past: { reported: 0 } } });
    const { code, data } = port.reply.result;
    const decoded = JSON.parse(new TextDecoder().decode(data));
    if (operation === "unknown") assert.ok(code && decoded.error);
    else assert.ok(!code && decoded.version);
  }

  let reply;
  global.self = { postMessage(payload, list) { reply = transfer(payload, list); } };
  global.editorFrame = frame;
  global.importScripts = () => {};
  require("./worker.js");
  const run = async fields => {
    await self.onmessage({ data: { generation: 7, offset: 0, ...fields } });
    assert.equal(reply.generation, 7);
    return reply;
  };
  for (const [from, fixture, replacement] of [
    ["docx", "docx-heading.docx", "North room"],
    ["pptx", "pptx-inline-formatting.pptx", "Read the gauge."],
    ["xlsx", "xlsx-cached-formula.xlsx", "12"],
  ]) {
    const newFile = () => new Uint8Array(fs.readFileSync(path.join(__dirname, "../conformance/fixtures/reader-baseline", fixture)));
    const doc = { source: fixture, from };
    const open = await run({ ...doc, file: newFile() });
    const { header, body } = frame(open.view);
    const [row] = JSON.parse(new TextDecoder().decode(body));
    const change = { address: row.address, kind: row.kind, new: replacement, expect_sha256: header.revision };
    const result = await run({ ...doc, file: open.output, change });
    const { header: receipt, body: edited } = frame(result.output);
    assert.equal(receipt.receipt.base.digest, header.revision);
    assert.ok(Array.isArray(receipt.receipt.moves));
    assert.deepEqual([...edited.slice(0, 2)], [80, 75]);
    if (from === "xlsx") {
      assert.deepEqual(receipt.formula_deltas.map(d => [d.before, d.after]), [["11", "15"], ["5", "9"]]);
      const invalid = await run({ ...doc, file: newFile(), change: { ...change, kind: "formula", new: "=A1" } });
      assert.match(new TextDecoder().decode(invalid.reason), /recalculate/);
      assert.deepEqual(invalid.file, newFile());
    }
    const stale = await run({ ...doc, file: edited, change });
    assert.match(new TextDecoder().decode(stale.reason), /E_ADDRESS_STALE/);
    const reopened = await run({ ...doc, file: stale.file });
    const rows = JSON.parse(new TextDecoder().decode(frame(reopened.view).body));
    assert.equal(rows[0].text, replacement);
    if (from === "xlsx") assert.deepEqual(rows.slice(2).map(row => row.display), ["15", "9"]);
  }
}

check().catch(error => { console.error(error); process.exitCode = 1; });
