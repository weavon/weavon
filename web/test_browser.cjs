"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { spawn } = require("node:child_process");
const { once } = require("node:events");
const playwright = require("playwright");
const axe = require("axe-core");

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
