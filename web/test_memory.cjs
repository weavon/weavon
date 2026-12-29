"use strict";

const assert = require("node:assert/strict");
const path = require("node:path");
const frame = require("./frame.js");
const mib = Number(process.argv[3] || "16");
const encoder = new TextEncoder();
const decoder = new TextDecoder("utf-8", { fatal: true });
const peak = { js: 0, external: 0, combined: 0 };

function sample() {
  const { heapUsed, external } = process.memoryUsage();
  peak.js = Math.max(peak.js, heapUsed);
  peak.external = Math.max(peak.external, external);
  peak.combined = Math.max(peak.combined, heapUsed + external);
  return { heapUsed, external };
}

async function run() {
  assert.ok(global.gc, "Start Node with --expose-gc");
  assert.ok([16, 64].includes(mib));
  const timer = setInterval(sample, 2);
  try {
    require(path.resolve(process.argv[2], "weavon.local.js"));
    sample();
    const api = await loadWeavon();
    const decode = sample();
    const file = new Uint8Array(mib << 20).fill(97);
    for (let i = 127; i < file.length; i += 128) file[i] = 10;
    const send = fields => {
      const body = encoder.encode(JSON.stringify({ protocol: "editor.v1", source: "notes.txt", from: "plain", ...fields }));
      const result = api.send("edit", { body, maxBytes: mib << 20, parts: new Map([["input", file]]) });
      sample();
      return result;
    };
    const retained = [];
    for (let i = 0; i < 5; i++) {
      const { code, data } = send({ action: "open", offset: i });
      assert.equal(code, 0);
      const { header, body } = frame(data);
      assert.equal(header.total, file.length / 128 + 1);
      const row = JSON.parse(decoder.decode(body))[0];
      assert.equal(row.address, "notes.txt#b" + (i + 1));
      const result = send({ action: "apply", address: row.address, new: "b".repeat(127), expect_sha256: header.revision });
      if (mib === 64) {
        assert.notEqual(result.code, 0);
        assert.match(decoder.decode(result.data), /output limit/);
      } else {
        assert.equal(result.code, 0);
        const edited = frame(result.data).body;
        assert.equal(edited.byteLength, file.byteLength);
        assert.equal(edited[i * 128], 98);
      }
      global.gc();
      retained.push({ ...sample(), pages: api.memoryPages });
    }
    assert.ok(peak.combined < 256 << 20);
    console.log(JSON.stringify({ mib, decode, peak, retained }));
  } finally {
    clearInterval(timer);
  }
}

run().catch(error => { console.error(error); process.exitCode = 1; });
