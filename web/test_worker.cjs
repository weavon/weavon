"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const zlib = require("node:zlib");
const frame = require("./frame.js");
const { pathToFileURL } = require("node:url");
const directory = path.resolve(process.argv[2]);
const fixtures = path.join(__dirname, "../conformance/fixtures/reader-baseline");

function transfer(payload, list) {
  assert.ok(list.length > 0);
  const reply = structuredClone(payload, { transfer: list });
  for (const buffer of list) assert.equal(buffer.byteLength, 0);
  return reply;
}

function patchZip(zipBytes, replacements) {
  const buf = Buffer.from(zipBytes);
  let eocd = -1;
  for (let i = buf.length - 22; i >= 0; i--) {
    if (buf.readUInt32LE(i) === 0x06054b50) {
      eocd = i;
      break;
    }
  }
  assert.notEqual(eocd, -1);
  const entryCount = buf.readUInt16LE(eocd + 10);
  let cdOffset = buf.readUInt32LE(eocd + 16);
  const entries = [];
  for (let i = 0; i < entryCount; i++) {
    assert.equal(buf.readUInt32LE(cdOffset), 0x02014b50);
    const method = buf.readUInt16LE(cdOffset + 10);
    const compSize = buf.readUInt32LE(cdOffset + 20);
    const nameLen = buf.readUInt16LE(cdOffset + 28);
    const extraLen = buf.readUInt16LE(cdOffset + 30);
    const commentLen = buf.readUInt16LE(cdOffset + 32);
    const localOffset = buf.readUInt32LE(cdOffset + 42);
    const name = buf.subarray(cdOffset + 46, cdOffset + 46 + nameLen).toString("utf8");
    const localNameLen = buf.readUInt16LE(localOffset + 26);
    const localExtraLen = buf.readUInt16LE(localOffset + 28);
    const dataStart = localOffset + 30 + localNameLen + localExtraLen;
    const raw = buf.subarray(dataStart, dataStart + compSize);
    const data = Object.hasOwn(replacements, name)
      ? Buffer.from(replacements[name], "utf8")
      : method === 0 ? raw : zlib.inflateRawSync(raw);
    entries.push({ name, data });
    cdOffset += 46 + nameLen + extraLen + commentLen;
  }
  const seen = new Set(entries.map(entry => entry.name));
  for (const [name, content] of Object.entries(replacements)) {
    if (!seen.has(name)) entries.push({ name, data: Buffer.from(content, "utf8") });
  }
  const locals = [];
  const centrals = [];
  let offset = 0;
  for (const { name, data } of entries) {
    const nameBuf = Buffer.from(name, "utf8");
    const comp = zlib.deflateRawSync(data);
    const crc = zlib.crc32(data) >>> 0;
    const local = Buffer.alloc(30 + nameBuf.length);
    local.writeUInt32LE(0x04034b50, 0);
    local.writeUInt16LE(20, 4);
    local.writeUInt16LE(8, 8);
    local.writeUInt32LE(crc, 14);
    local.writeUInt32LE(comp.length, 18);
    local.writeUInt32LE(data.length, 22);
    local.writeUInt16LE(nameBuf.length, 26);
    nameBuf.copy(local, 30);
    locals.push(local, comp);
    const cd = Buffer.alloc(46 + nameBuf.length);
    cd.writeUInt32LE(0x02014b50, 0);
    cd.writeUInt16LE(20, 4);
    cd.writeUInt16LE(20, 6);
    cd.writeUInt16LE(8, 10);
    cd.writeUInt32LE(crc, 16);
    cd.writeUInt32LE(comp.length, 20);
    cd.writeUInt32LE(data.length, 24);
    cd.writeUInt16LE(nameBuf.length, 28);
    cd.writeUInt32LE(offset, 42);
    nameBuf.copy(cd, 46);
    centrals.push(cd);
    offset += local.length + comp.length;
  }
  const cdSize = centrals.reduce((sum, b) => sum + b.length, 0);
  const end = Buffer.alloc(22);
  end.writeUInt32LE(0x06054b50, 0);
  end.writeUInt16LE(entries.length, 8);
  end.writeUInt16LE(entries.length, 10);
  end.writeUInt32LE(cdSize, 12);
  end.writeUInt32LE(offset, 16);
  return new Uint8Array(Buffer.concat([...locals, ...centrals, end]));
}

async function check() {
  const api = await import(pathToFileURL(path.resolve(__dirname, "../crates/weavon-wasm/js/weavon.mjs")));
  const port = { postMessage(payload, list) { this.reply = transfer(payload, list); } };
  api.serveWorker(port);
  require(path.join(directory, "weavon.local.js"));
  const wasm = await loadWeavon();
  const encoder = new TextEncoder();
  const decoder = new TextDecoder("utf-8", { fatal: true });
  port.onmessage({ data: { module: wasm.module } });
  for (const operation of ["version", "unknown", "version"]) {
    port.onmessage({ data: { operation, hooks: 0, past: { reported: 0 } } });
    const { code, data } = port.reply.result;
    const decoded = JSON.parse(decoder.decode(data));
    if (operation === "unknown") assert.ok(code && decoded.error);
    else assert.ok(!code && decoded.version);
  }

  const xlsxFixture = new Uint8Array(fs.readFileSync(path.join(fixtures, "xlsx-cached-formula.xlsx")));
  const sendDirect = (engine, bytes, req) => {
    const out = engine.send("edit", {
      body: encoder.encode(JSON.stringify({ protocol: "editor.v1", ...req })),
      parts: new Map([["input", bytes]]),
    });
    if (out.code !== 0) assert.fail(decoder.decode(out.data));
    return frame(out.data);
  };
  await wasm.restart();
  assert.ok(wasm.memoryPages > 0);
  const afterRestartOpen = sendDirect(wasm, xlsxFixture, { source: "r.xlsx", from: "xlsx", action: "open", offset: 0 });
  const afterRestartApply = sendDirect(wasm, xlsxFixture, {
    source: "r.xlsx",
    from: "xlsx",
    action: "apply",
    address: "r.xlsx#Totals/A1:A1",
    kind: "number",
    new: "12",
    expect_sha256: afterRestartOpen.header.revision,
  });
  assert.deepEqual(afterRestartApply.header.formula_deltas.map(d => [d.before, d.after]), [["11", "15"], ["5", "9"]]);

  port.onmessage({
    data: {
      operation: "edit",
      body: encoder.encode(JSON.stringify({
        protocol: "editor.v1",
        source: "w.xlsx",
        from: "xlsx",
        action: "apply",
        address: "w.xlsx#Totals/A1:A1",
        kind: "number",
        new: "12",
        expect_sha256: afterRestartOpen.header.revision,
      })),
      parts: new Map([["input", xlsxFixture]]),
      hooks: 0,
      past: { reported: 0 },
    },
  });
  if (port.reply.result.code !== 0) assert.fail(decoder.decode(port.reply.result.data));
  assert.deepEqual(frame(port.reply.result.data).header.formula_deltas.map(d => d.after), ["15", "9"]);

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
    const newFile = () => new Uint8Array(fs.readFileSync(path.join(fixtures, fixture)));
    const doc = { source: fixture, from };
    const open = await run({ ...doc, file: newFile() });
    const { header, body } = frame(open.view);
    const [row] = JSON.parse(decoder.decode(body));
    const change = { address: row.address, kind: row.kind, new: replacement, expect_sha256: header.revision };
    const result = await run({ ...doc, file: open.output, change });
    const { header: receipt, body: edited } = frame(result.output);
    assert.equal(receipt.receipt.base.digest, header.revision);
    assert.ok(Array.isArray(receipt.receipt.moves));
    assert.deepEqual([...edited.slice(0, 2)], [80, 75]);
    if (from === "xlsx") {
      assert.deepEqual(receipt.formula_deltas.map(d => [d.before, d.after]), [["11", "15"], ["5", "9"]]);
      const invalid = await run({ ...doc, file: newFile(), change: { ...change, kind: "formula", new: "=A1" } });
      const msg = decoder.decode(invalid.reason);
      assert.match(msg, /Totals\/A1/);
      assert.match(msg, /depends on its own cell/);
      assert.deepEqual(invalid.file, newFile());
    }
    const stale = await run({ ...doc, file: edited, change });
    assert.match(decoder.decode(stale.reason), /E_ADDRESS_STALE/);
    const reopened = await run({ ...doc, file: stale.file });
    const rows = JSON.parse(decoder.decode(frame(reopened.view).body));
    assert.equal(rows[0].text, replacement);
    if (from === "xlsx") assert.deepEqual(rows.slice(2).map(row => row.display), ["15", "9"]);
  }

  const definedBook = patchZip(xlsxFixture, {
    "xl/workbook.xml": '<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Totals" sheetId="1" r:id="rSheet1"/></sheets><definedNames><definedName name="Nums">Totals!$A$1:$B$1</definedName><definedName name="LocalBonus" localSheetId="0">Totals!$B$1*2</definedName><definedName name="Label">"Sum="&amp;SUM(Nums)</definedName></definedNames></workbook>',
    "xl/worksheets/sheet1.xml": '<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><dimension ref="A1:C2"/><sheetData><row r="1"><c r="A1" t="n"><v>8</v></c><c r="B1" t="n"><v>3</v></c></row><row r="2"><c r="A2" t="n"><f>SUM(Nums)</f><v>11</v></c><c r="B2" t="n"><f>LocalBonus+A1</f><v>14</v></c><c r="C2" t="str"><f>Label</f><v>Sum=11</v></c></row></sheetData></worksheet>',
  });
  const defOpen = await run({ source: "defined.xlsx", from: "xlsx", file: definedBook });
  const defRev = frame(defOpen.view).header.revision;
  const defRes = await run({
    source: "defined.xlsx",
    from: "xlsx",
    file: defOpen.output,
    change: { address: "defined.xlsx#Totals/A1:A1", kind: "number", new: "12", expect_sha256: defRev },
  });
  assert.equal(defRes.reason, undefined);
  assert.deepEqual(
    frame(defRes.output).header.formula_deltas.map(d => [d.before, d.after]),
    [["11", "15"], ["14", "18"], ["Sum=11", "Sum=15"]],
  );

  const hiddenBook = patchZip(xlsxFixture, {
    "xl/worksheets/sheet1.xml": '<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><dimension ref="A1:B4"/><sheetData><row r="1"><c r="A1" t="n"><v>10</v></c></row><row r="2" hidden="1"><c r="A2" t="n"><v>20</v></c></row><row r="3"><c r="A3" t="n"><v>5</v></c></row><row r="4"><c r="A4" t="n"><f>SUBTOTAL(109,A1:A3)</f><v>15</v></c><c r="B4" t="n"><f>SUBTOTAL(9,A1:A3)</f><v>35</v></c></row></sheetData></worksheet>',
  });
  const hidOpen = await run({ source: "hidden.xlsx", from: "xlsx", file: hiddenBook });
  const hidRes = await run({
    source: "hidden.xlsx",
    from: "xlsx",
    file: hidOpen.output,
    change: { address: "hidden.xlsx#Totals/A1:A1", kind: "number", new: "12", expect_sha256: frame(hidOpen.view).header.revision },
  });
  assert.equal(hidRes.reason, undefined);
  assert.deepEqual(frame(hidRes.output).header.formula_deltas.map(d => [d.before, d.after]), [["15", "17"], ["35", "37"]]);

  const tableBook = patchZip(xlsxFixture, {
    "xl/worksheets/sheet1.xml": '<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><dimension ref="A1:C6"/><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>Group</t></is></c><c r="B1" t="inlineStr"><is><t>Amount</t></is></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>x</t></is></c><c r="B2" t="n"><v>10</v></c></row><row r="3" hidden="1"><c r="A3" t="inlineStr"><is><t>y</t></is></c><c r="B3" t="n"><v>20</v></c></row><row r="4"><c r="A4" t="inlineStr"><is><t>x</t></is></c><c r="B4" t="n"><v>5</v></c></row><row r="6"><c r="B6" t="n"><f>SUBTOTAL(9,B2:B4)</f><v>15</v></c><c r="C6" t="n"><v>1</v></c></row></sheetData><tableParts count="1"><tablePart r:id="rTable1"/></tableParts></worksheet>',
    "xl/worksheets/_rels/sheet1.xml.rels": '<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rTable1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/table" Target="../tables/table1.xml"/></Relationships>',
    "xl/tables/table1.xml": '<?xml version="1.0" encoding="UTF-8"?><table xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" id="1" name="Items" displayName="Items" ref="A1:B4" headerRowCount="1" totalsRowCount="0"><autoFilter ref="A1:B4"><filterColumn colId="0"><filters><filter val="x"/></filters></filterColumn></autoFilter><tableColumns count="2"><tableColumn id="1" name="Group"/><tableColumn id="2" name="Amount"/></tableColumns></table>',
  });
  const tblOpen = await run({ source: "table.xlsx", from: "xlsx", file: tableBook });
  const tblKeep = await run({
    source: "table.xlsx",
    from: "xlsx",
    file: tblOpen.output,
    change: { address: "table.xlsx#Totals/C6:C6", kind: "number", new: "2", expect_sha256: frame(tblOpen.view).header.revision },
  });
  assert.equal(tblKeep.reason, undefined);
  assert.deepEqual(frame(tblKeep.output).header.formula_deltas, []);
  const tblEdit = await run({
    source: "table.xlsx",
    from: "xlsx",
    file: frame(tblKeep.output).body,
    change: { address: "table.xlsx#Totals/B2:B2", kind: "number", new: "12", expect_sha256: frame(tblKeep.view).header.revision },
  });
  assert.equal(tblEdit.reason, undefined);
  assert.deepEqual(frame(tblEdit.output).header.formula_deltas.map(d => [d.before, d.after]), [["15", "17"]]);

  const plain100 = encoder.encode(Array.from({ length: 100 }, (_, i) => `line ${i + 1}`).join("\n"));
  const pOpen = await run({ source: "notes.txt", from: "plain", file: plain100 });
  const pRes = await run({
    source: "notes.txt",
    from: "plain",
    file: pOpen.output,
    change: { address: "notes.txt#b1", kind: "text", new: "line 1a\nline 1b", expect_sha256: frame(pOpen.view).header.revision },
  });
  assert.equal(pRes.reason, undefined);
  const pFrame = frame(pRes.output);
  assert.equal(pFrame.header.receipt.moves.length + pFrame.header.moves_omitted, 99);
  assert.equal(decoder.decode(pFrame.body).split("\n").length, 101);

  const md100 = encoder.encode(Array.from({ length: 100 }, (_, i) => `Paragraph ${i + 1}.`).join("\n\n"));
  const mOpen = await run({ source: "notes.md", from: "markdown", file: md100 });
  const mRes = await run({
    source: "notes.md",
    from: "markdown",
    file: mOpen.output,
    change: { address: "notes.md#b1", kind: "text", new: "Paragraph 1a.\n\nParagraph 1b.", expect_sha256: frame(mOpen.view).header.revision },
  });
  assert.equal(mRes.reason, undefined);
  const mFrame = frame(mRes.output);
  assert.equal(mFrame.header.receipt.moves.length + mFrame.header.moves_omitted, 99);
  assert.equal(frame(mRes.view).header.total, 101);

  let sixtyRows = '<row r="1"><c r="A1" t="n"><v>8</v></c><c r="B1" t="n"><f>A1+1</f><v>9</v></c></row>';
  for (let r = 2; r <= 60; r++) {
    sixtyRows += `<row r="${r}"><c r="B${r}" t="n"><f>A1+${r}</f><v>${8 + r}</v></c></row>`;
  }
  const sixtyBook = patchZip(xlsxFixture, {
    "xl/worksheets/sheet1.xml": `<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><dimension ref="A1:B60"/><sheetData>${sixtyRows}</sheetData></worksheet>`,
  });
  const sOpen = await run({ source: "sixty.xlsx", from: "xlsx", file: sixtyBook });
  const sRes = await run({
    source: "sixty.xlsx",
    from: "xlsx",
    file: sOpen.output,
    change: { address: "sixty.xlsx#Totals/A1:A1", kind: "number", new: "12", expect_sha256: frame(sOpen.view).header.revision },
  });
  assert.equal(sRes.reason, undefined);
  const sFrame = frame(sRes.output);
  assert.equal(sFrame.header.formula_deltas.length + (sFrame.header.formula_deltas_omitted || 0), 60);
  const sPage2 = await run({ source: "sixty.xlsx", from: "xlsx", file: sFrame.body, offset: 32 });
  const sPage2Rows = JSON.parse(decoder.decode(frame(sPage2.view).body));
  assert.equal(sPage2Rows.at(-1).display, "72");

  const docxFile = new Uint8Array(fs.readFileSync(path.join(fixtures, "docx-heading.docx")));
  const dOpen = await run({ source: "d.docx", from: "docx", file: docxFile });
  const dClear = await run({
    source: "d.docx",
    from: "docx",
    file: dOpen.output,
    change: { address: "d.docx#b1", kind: "text", new: "", expect_sha256: frame(dOpen.view).header.revision },
  });
  assert.equal(dClear.reason, undefined);
  const dClearRows = JSON.parse(decoder.decode(frame(dClear.view).body));
  assert.equal(dClearRows[0].address, "d.docx#b1");
  assert.equal(dClearRows[0].text, "");
  const dRestore = await run({
    source: "d.docx",
    from: "docx",
    file: frame(dClear.output).body,
    change: { address: "d.docx#b1", kind: "text", new: "Back again", expect_sha256: frame(dClear.view).header.revision },
  });
  assert.equal(dRestore.reason, undefined);
  assert.equal(JSON.parse(decoder.decode(frame(dRestore.view).body))[0].text, "Back again");

  const litOpen = await run({ source: "lit.xlsx", from: "xlsx", file: new Uint8Array(xlsxFixture) });
  const litRes = await run({
    source: "lit.xlsx",
    from: "xlsx",
    file: litOpen.output,
    change: { address: "lit.xlsx#Totals/A2:A2", kind: "number", new: "42", expect_sha256: frame(litOpen.view).header.revision },
  });
  assert.equal(litRes.reason, undefined);
  assert.deepEqual(frame(litRes.output).header.formula_deltas, []);
}

check().catch(error => { console.error(error); process.exitCode = 1; });
