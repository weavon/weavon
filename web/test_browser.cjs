"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const zlib = require("node:zlib");
const { spawn } = require("node:child_process");
const { once } = require("node:events");
const playwright = require("playwright");
const axe = require("axe-core");

function patchZip(zipBytes, replacements) {
  const buf = Buffer.from(zipBytes);
  let eocd = -1;
  for (let i = buf.length - 22; i >= 0; i--) {
    if (buf.readUInt32LE(i) === 0x06054b50) { eocd = i; break; }
  }
  assert.notEqual(eocd, -1);
  const entryCount = buf.readUInt16LE(eocd + 10);
  let cdOffset = buf.readUInt32LE(eocd + 16);
  const entries = [];
  for (let i = 0; i < entryCount; i++) {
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
  return Buffer.concat([...locals, ...centrals, end]);
}

const directory = process.argv[2];
const fixtures = path.resolve(__dirname, "../conformance/fixtures/reader-baseline");
const text = { name: "notes.md", mimeType: "text/markdown", buffer: Buffer.from("# Notes\n\nFieldwork\n\nLast line\n") };
const examples = [
  [text, "Fieldwork", ["Morning", "Evening"], 1],
  ["docx-heading.docx", "Pump room", ["North room", "South room"], 0],
  ["pptx-inline-formatting.pptx", "Use the small key. Press reset.", ["Read the gauge.", "Open the door."], 0],
  ["xlsx-cached-formula.xlsx", "8", ["12", "13"], 0],
];

function summary(values) {
  const sorted = values.slice().sort((a, b) => a - b);
  const mid = Math.floor(sorted.length / 2);
  return [sorted[0], (sorted[mid] + sorted.at(-mid - 1)) / 2, sorted.at(-1)].map(n => +n.toFixed(2));
}

async function checkAxe(page) {
  const violations = await page.evaluate(async () => {
    const result = await axe.run(document, { runOnly: { type: "tag", values: ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"] } });
    return result.violations.map(v => [v.id, v.impact, v.nodes.map(node => node.target)]);
  });
  assert.deepEqual(violations, []);
}

function instrument() {
  const marks = window.marks = { attempts: [], pages: 0, active: 0, errors: [], delivered: 0 };
  const draw = CanvasRenderingContext2D.prototype.fillText;
  CanvasRenderingContext2D.prototype.fillText = function (text, ...rest) {
    if (this.canvas.id === "preview" && marks.paint) marks.paint.push(text);
    return draw.call(this, text, ...rest);
  };
  window.Worker = class extends Worker {
    constructor(...args) {
      super(...args);
      marks.active++;
      this.addEventListener("message", ({ data }) => {
        marks.delivered++;
        marks.pages = Math.max(marks.pages, data.pages || 0);
        if (data.reason) marks.errors.push(new TextDecoder().decode(data.reason));
        if (!marks.paint) return;
        const received = performance.now();
        requestAnimationFrame(() => {
          const drawn = performance.now();
          setTimeout(() => {
            marks.attempts.push({ ms: performance.now() - marks.start,
              worker: received - marks.start, frame: drawn - received,
              painted: marks.paint, selected: document.activeElement.textContent });
            marks.paint = null;
          }, 0);
        });
      });
    }
    terminate() { marks.active--; super.terminate(); }
  };
  for (const action of ["change", "submit"]) {
    document.addEventListener(action, event => {
      if (event.target.id !== (action === "change" ? "file" : "change")) return;
      marks.paint = [];
      marks.start = performance.now();
    }, true);
  }
}

async function drive(name, url, requests) {
  const browser = await playwright[name].launch({headless: true,
    ...(name === "chromium" ? {args: ["--enable-precise-memory-info", "--js-flags=--max-old-space-size=256"]} : {})});
  try {
    const context = await browser.newContext({ viewport: { width: 1200, height: 800 } });
    const page = await context.newPage();
    const errors = [];
    const local = [];
    page.on("pageerror", error => errors.push(error.message));
    page.on("request", request => {
      const uri = new URL(request.url());
      if (uri.origin !== new URL(url).origin || request.method() !== "GET" || uri.search) errors.push(request.url());
    });
    await page.addInitScript(instrument);
    const response = await page.goto(url);
    for (const delivered of [response, await context.request.get(url + "worker.js")]) {
      const policy = delivered.headers()["content-security-policy"].split("; ");
      for (const rule of ["connect-src 'none'", "script-src 'self' 'wasm-unsafe-eval'", "worker-src 'self'"]) {
        assert.ok(policy.includes(rule));
      }
    }
    const serverPolicy = (await context.request.get(url + "server.html")).headers()["content-security-policy"].split("; ");
    assert.ok(serverPolicy.includes("default-src 'self'"));
    assert.ok(serverPolicy.includes("script-src 'self' 'wasm-unsafe-eval'"));
    const offlinePolicy = (await context.request.get(url + "offline.js")).headers()["content-security-policy"].split("; ");
    assert.ok(offlinePolicy.includes("default-src 'none'"));
    assert.ok(offlinePolicy.includes("connect-src 'self'"));
    await page.waitForFunction(() => navigator.serviceWorker.controller && document.fonts.status === "loaded");
    await context.setOffline(true);
    await page.reload({ waitUntil: "load" });
    await page.waitForFunction(() => navigator.serviceWorker.controller && document.fonts.status === "loaded");
    await page.evaluate(axe.source);
    await checkAxe(page);
    const baseline = requests.length;
    page.on("request", request => {
      if (new URL(request.url()).protocol === "blob:") return;
      if (!["worker.js", "frame.js", "weavon.local.js"].includes(new URL(request.url()).pathname.slice(1))) local.push(request.url());
    });
    async function measured(action) {
      const count = await page.evaluate(() => marks.attempts.length);
      await action();
      await page.waitForFunction(n => marks.attempts.length > n || document.querySelector("#status").classList.contains("error"),
        count, {timeout: 15000});
      const record = await page.evaluate(() => marks.attempts.at(-1));
      assert.equal(await page.locator("#status").getAttribute("class") === "error", false, await page.textContent("#status"));
      assert.ok(record);
      return record;
    }

    const close = async () => {
      await page.click("#close");
      assert.equal(await page.evaluate(() => marks.active), 0);
      assert.equal(await page.inputValue("#value"), "");
      assert.equal(await page.locator("#addresses button").count(), 0);
      assert.equal(await page.evaluate(() => document.activeElement.id), "pick");
    };

    const select = async index => {
      if (index) await page.keyboard.press("ArrowDown");
      await page.keyboard.press("Enter");
      assert.equal(await page.evaluate(() => document.activeElement.id), "value");
    };
    const cold = [], warm = [], worker = [], frames = [];
    const byFormat = {};
    for (const [example, initial, replacements, index] of examples) {
      const input = typeof example === "string" ? path.join(fixtures, example) : example;
      const ext = (example.name || example).split(".").pop();
      const first = await measured(() => page.setInputFiles("#file", input));
      cold.push(first.ms);
      assert.ok(first.painted.includes(initial), JSON.stringify(first));
      await select(index);
      assert.equal(await page.inputValue("#value"), initial);
      const times = [];
      for (let run = 0; run < 6; run++) {
        const next = replacements[run % 2];
        await page.fill("#value", next);
        const result = await measured(() => run % 2 ? page.click("#apply") : page.keyboard.press("Control+Enter"));
        assert.ok(result.painted.includes(next), JSON.stringify(result));
        assert.ok(result.selected.includes(next), JSON.stringify(result));
        assert.equal(await page.inputValue("#value"), next);
        if (ext === "xlsx") {
          const total = String(Number(next) + 3);
          assert.ok(result.painted.includes(total));
          assert.match(await page.textContent("#totals"), new RegExp("to " + total + "\\."));
        }
        times.push(result.ms);
        warm.push(result.ms);
        worker.push(result.worker);
        frames.push(result.frame);
      }
      byFormat[ext] = summary(times);
      await checkAxe(page);
      const [download] = await Promise.all([page.waitForEvent("download"), page.click("#save")]);
      const bytes = fs.readFileSync(await download.path());
      if (ext === "md") assert.equal(bytes.toString(), "# Notes\n\nEvening\n\nLast line\n");
      await close();
      const reopened = await measured(() => page.setInputFiles("#file",
        {name: download.suggestedFilename(), mimeType: "application/octet-stream", buffer: bytes}));
      cold.push(reopened.ms);
      assert.ok(reopened.painted.includes(replacements[1]));
      if (ext === "xlsx") assert.ok(reopened.painted.includes("16"));
      await page.evaluate(() => { document.body.style.zoom = "200%"; });
      assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
      await page.evaluate(() => { document.body.style.zoom = ""; });
      await page.setViewportSize({width: 320, height: 600});
      assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
      await page.setViewportSize({width: 1200, height: 800});
      await close();
    }
    const live = await page.evaluate(() => marks.active);
    assert.equal(live, 0);
    await page.evaluate(() => {
      const input = document.getElementById("file");
      function open(name, text) {
        const data = new DataTransfer();
        data.items.add(new File([text], name));
        input.files = data.files;
        input.dispatchEvent(new Event("change", {bubbles: true}));
      }
      open("discard.txt", "obsolete");
      open("actual.txt", "current");
    });
    await page.waitForFunction(() => document.querySelector("#value").value === "current");
    assert.equal(await page.evaluate(() => marks.active), 1);
    await close();

    const xlsxBase = fs.readFileSync(path.join(fixtures, "xlsx-cached-formula.xlsx"));
    const definedXlsx = patchZip(xlsxBase, {
      "xl/workbook.xml": '<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Totals" sheetId="1" r:id="rSheet1"/></sheets><definedNames><definedName name="Nums">Totals!$A$1:$B$1</definedName></definedNames></workbook>',
      "xl/worksheets/sheet1.xml": '<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><dimension ref="A1:B2"/><sheetData><row r="1"><c r="A1" t="n"><v>8</v></c><c r="B1" t="n"><v>3</v></c></row><row r="2"><c r="A2" t="n"><f>SUM(Nums)</f><v>11</v></c><c r="B2" t="n"><f>A1-B1</f><v>5</v></c></row></sheetData></worksheet>',
    });
    await measured(() => page.setInputFiles("#file", {
      name: "defined.xlsx", mimeType: "application/octet-stream", buffer: definedXlsx,
    }));
    await page.fill("#value", "12");
    const defApply = await measured(() => page.click("#apply"));
    assert.ok(defApply.painted.includes("15"));
    assert.doesNotMatch(await page.textContent("#totals"), /#NAME\?/);
    assert.match(await page.textContent("#totals"), /to 15\./);
    await close();

    await measured(() => page.setInputFiles("#file", {
      name: "hundred.txt", mimeType: "text/plain",
      buffer: Buffer.from(Array.from({ length: 100 }, (_, i) => `line ${i + 1}`).join("\n")),
    }));
    await page.fill("#value", "line 1a\nline 1b");
    await measured(() => page.click("#apply"));
    assert.match(await page.textContent("#range"), /of 101/);
    await close();

    await measured(() => page.setInputFiles("#file", {
      name: "hundred.md", mimeType: "text/markdown",
      buffer: Buffer.from(Array.from({ length: 100 }, (_, i) => `Paragraph ${i + 1}.`).join("\n\n")),
    }));
    await page.fill("#value", "Paragraph 1a.\n\nParagraph 1b.");
    await measured(() => page.click("#apply"));
    assert.match(await page.textContent("#range"), /of 101/);
    await close();

    let sixtyRows = '<row r="1"><c r="A1" t="n"><v>8</v></c><c r="B1" t="n"><f>A1+1</f><v>9</v></c></row>';
    for (let r = 2; r <= 60; r++) {
      sixtyRows += `<row r="${r}"><c r="B${r}" t="n"><f>A1+${r}</f><v>${8 + r}</v></c></row>`;
    }
    const sixtyXlsx = patchZip(xlsxBase, {
      "xl/worksheets/sheet1.xml": `<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><dimension ref="A1:B60"/><sheetData>${sixtyRows}</sheetData></worksheet>`,
    });
    await measured(() => page.setInputFiles("#file", {
      name: "sixty.xlsx", mimeType: "application/octet-stream", buffer: sixtyXlsx,
    }));
    await page.fill("#value", "12");
    await measured(() => page.click("#apply"));
    assert.match(await page.textContent("#totals"), /to 13\./);
    assert.match(await page.textContent("#totals"), /more formula/);
    await close();

    const peak = await measureMemory(page, context, name);
    const marks = await page.evaluate(() => window.marks);
    await close();
    assert.deepEqual(marks.errors, []);
    await page.setInputFiles("#file", {name: "bad.docx", mimeType: "application/octet-stream",
      buffer: Buffer.from("This is not a Word file")});
    await page.waitForFunction(() => document.querySelector("#status").classList.contains("error"));
    assert.equal(await page.evaluate(() => marks.errors.length), 1);
    assert.equal(await page.evaluate(() => marks.active), 0);
    assert.equal(await page.locator("#desk").isVisible(), false);
    await page.evaluate(() => {
      const input = document.getElementById("file");
      const files = new DataTransfer();
      files.items.add(new File([new Uint8Array((16 << 20) + 1)], "too-big.txt"));
      input.files = files.files;
      input.dispatchEvent(new Event("change", {bubbles: true}));
    });
    assert.match(await page.textContent("#status"), /at most 16 MiB/);
    assert.equal(await page.evaluate(() => marks.active), 0);
    assert.deepEqual(errors, []);
    assert.deepEqual(local, []);
    assert.deepEqual(requests.slice(baseline), []);
    console.log(JSON.stringify({ name, version: browser.version(), warm: summary(warm), byFormat, samples: warm.length,
      worker: summary(worker), frame: summary(frames), cold: summary(cold), starts: cold.length,
      pages: marks.pages, ...peak, violations: 0, errors: 0, network: 0 }));
    assert.ok(Math.max(...warm) < 50, "Warm Apply took at least 50 ms");
  } finally {
    await browser.close();
  }
}

async function measureMemory(page, context, name) {
  const session = name === "chromium" ? await context.newCDPSession(page) : null;
  const results = {};
  let running = true;
  let worker;
  let seq = 0;
  if (session) {
    session.on("Target.attachedToTarget", ({sessionId, targetInfo}) => {
      if (targetInfo.type === "worker") worker = sessionId;
    });
    session.on("Target.receivedMessageFromTarget", ({message}) => {
      const usage = JSON.parse(message).result;
      if (usage?.usedSize) {
        results.workerHeap = Math.max(results.workerHeap || 0, usage.usedSize);
        results.workerBacking = Math.max(results.workerBacking || 0, usage.backingStorageSize);
      }
    });
    await session.send("Target.setAutoAttach", {autoAttach: true, waitForDebuggerOnStart: false, flatten: false});
  }
  const sample = async () => {
    while (session && running) {
      const usage = await session.send("Runtime.getHeapUsage");
      if (worker) {
        await session.send("Target.sendMessageToTarget", {
          sessionId: worker, message: JSON.stringify({ id: ++seq, method: "Runtime.getHeapUsage" }),
        });
      }
      results.pageHeap = Math.max(results.pageHeap || 0, usage.usedSize);
      results.pageBacking = Math.max(results.pageBacking || 0, usage.backingStorageSize);
      await new Promise(resolve => setTimeout(resolve, 5));
    }
  };
  const sampling = sample();
  try {
    await page.evaluate(() => {
      const data = new DataTransfer();
      data.items.add(new File([("a".repeat(127) + "\n").repeat(131072)], "limit.txt"));
      const field = document.getElementById("file");
      field.files = data.files;
      field.dispatchEvent(new Event("change", {bubbles: true}));
    });
    await page.waitForFunction(() => document.querySelector("#range").textContent.includes("131073"));
    await page.fill("#value", "b".repeat(127));
    await page.click("#apply");
    await page.waitForFunction(() => document.querySelector("#status").textContent.startsWith("Applied"));
    const [download] = await Promise.all([page.waitForEvent("download"), page.click("#save")]);
    const bytes = fs.readFileSync(await download.path());
    assert.equal(bytes.length, 16 << 20);
    assert.equal(bytes.slice(0, 128).toString(), "b".repeat(127) + "\n");
    assert.ok(bytes.subarray(128).equals(Buffer.from(("a".repeat(127) + "\n").repeat(131071))));
  } finally {
    running = false;
    await sampling;
    if (session) await session.detach();
  }
  if (session) assert.ok(results.workerHeap > 0, "Measure the dedicated worker heap");
  return results;
}

async function main() {
  const server = spawn("python3", ["-B", path.join(__dirname, "serve.py"), directory, "--port", "0"]);
  const requests = [];
  server.stderr.on("data", bytes => requests.push(bytes.toString()));
  try {
    const [line] = await once(server.stdout, "data");
    for (const name of ["chromium", "firefox", "webkit"]) {
      try {
        await drive(name, line.toString().trim(), requests);
      } catch (error) {
        console.error(name, error);
        process.exitCode = 1;
      }
    }
  } finally {
    server.kill();
  }
}

main().catch(error => { console.error(error); process.exitCode = 1; });
