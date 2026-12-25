// The playground: the Weavon WebAssembly module runs in this page. No
// document goes to a server.

import { createWeavon } from "./wasm/weavon.mjs";
import { announce, copyText, selectTab } from "./app.js";

const $ = (id) => document.getElementById(id);
const encoder = new TextEncoder();

const ui = {
  modes: $("pg-modes"),
  status: $("pg-status"),
  preset: $("pg-preset"),
  auto: $("pg-auto"),
  run: $("pg-run"),
  from: $("pg-from"),
  to: $("pg-to"),
  standalone: $("pg-standalone"),
  main: $("pg-main"),
  compat: $("pg-compat"),
  compatHint: $("pg-compat-hint"),
  diffTo: $("pg-diff-to"),
  maxTokens: $("pg-max-tokens"),
  overlap: $("pg-overlap"),
  lintFormat: $("pg-lint-format"),
  single: $("pg-pane-single"),
  pair: $("pg-pane-pair"),
  input: $("pg-input"),
  old: $("pg-old"),
  new: $("pg-new"),
  open: $("pg-open"),
  clear: $("pg-clear"),
  file: $("pg-file"),
  meta: $("pg-meta"),
  code: $("pg-code"),
  viewList: $("pg-views"),
  viewSource: $("pg-view-source"),
  viewPreview: $("pg-view-preview"),
  htmlFrame: $("pg-frame-html"),
  pdfFrame: $("pg-frame-pdf"),
  swap: $("pg-swap"),
  copy: $("pg-copy"),
  download: $("pg-download"),
};

const REPORT = `---
title: Quarterly report
---

# Summary

Revenue grew by 12%. The growth rate $r$ is

$$r = \\frac{R_{t} - R_{t-1}}{R_{t-1}}$$

| Region | Q3  | Q4  |
|--------|----:|----:|
| North  | 410 | 452 |
| South  | 388 | 437 |

The North figure includes one late order.[^late]

[^late]: The order arrived on 2 January.
`;

const TASKS = `## Release checklist

- [x] Tag the commit
- [ ] Upload the binaries
- [ ] Announce the release

\`\`\`rust
fn main() {
    println!("hello");
}
\`\`\`

Visit https://weavon.org for the docs.
`;

const ARTICLE = `<!doctype html>
<html>
<head><title>Field notes</title></head>
<body>
<nav><a href="/">Home</a> <a href="/blog">Blog</a></nav>
<article>
<h1>Field notes</h1>
<p>We measured the <strong>river level</strong> at <a href="/stations/7">station 7</a>.</p>
<ul><li>Morning: 1.2 m</li><li>Evening: 1.4 m</li></ul>
</article>
<footer>Copyright notice</footer>
</body>
</html>
`;

const GUIDE = `# Install

Download the program for your system.

## macOS

Move the program to a folder on your PATH.

## Linux

Make the file executable with chmod.

# Use

Give an input file and an output format.

## Options

Use --standalone for a complete document.
`;

const LINT = `# Report

![](chart.png)

### Results

See [this](https://example.com) for the data.
`;

const PRESETS = {
  convert: [
    { name: "Report with math and a table", input: REPORT, from: "markdown", to: "html-svg" },
    { name: "Task list and code (GFM)", input: TASKS, from: "gfm", to: "html" },
    { name: "Web page to clean Markdown", input: ARTICLE, from: "html", to: "markdown", main: true },
    { name: "Report as PDF 1.7", input: REPORT, from: "markdown", to: "pdf" },
    { name: "Pandoc JSON tree", input: "# Hello\n\nSome *text*.\n", from: "markdown", to: "json" },
  ],
  diff: [
    {
      name: "Contract clause",
      old: "# Term\n\nThe contract runs for 12 months.\n\nEither party can end it with 30 days notice.\n",
      new: "# Term\n\nThe contract runs for 24 months.\n\nEither party can end it with 60 days notice.\n\nThe price stays fixed.\n",
      to: "html",
    },
  ],
  chunk: [{ name: "Guide with headings", input: GUIDE, maxTokens: 24, overlap: 0 }],
  lint: [{ name: "Accessibility problems", input: LINT, format: "human" }],
  sniff: [
    { name: "HTML page", input: ARTICLE },
    { name: "Pandoc JSON", input: '{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[]}' },
    { name: "Plain Markdown", input: "# Hello\n\nSome *text*.\n" },
  ],
};

function previewStyle() {
  const dark = document.documentElement.dataset.theme === "dark";
  const fg = dark ? "#fafafa" : "#080808";
  const muted = dark ? "#c2c2c2" : "#404040";
  const thFg = dark ? "#a3a3a3" : "#595959";
  const bg = dark ? "#111111" : "#ffffff";
  const border = dark ? "#262626" : "#e2e2e2";
  const thBorder = dark ? "#444444" : "#bdbdbd";
  const preBg = dark ? "#141414" : "#f2f2f2";
  const preBorder = dark ? "#262626" : "#e2e2e2";
  return (
    `<style>html{color-scheme:${dark ? "dark" : "light"}}` +
    `body{font:15px/1.65 -apple-system,BlinkMacSystemFont,'Segoe UI',Helvetica,Arial,sans-serif;margin:1.2rem 1.4rem;color:${fg};background:${bg};font-variant-numeric:tabular-nums}` +
    `h1,h2,h3{font-weight:600;letter-spacing:-.035em;line-height:1.1}h1{font-size:28px;margin:.2rem 0 1rem}p{color:${muted}}` +
    `blockquote{margin:0 0 12px;padding-left:14px;border-left:2px solid ${fg};color:${thFg}}` +
    `table{border-collapse:collapse;margin:.75rem 0}td,th{border-bottom:1px solid ${border};padding:.35rem .8rem .35rem .25rem;text-align:left}` +
    `thead th{border-bottom:1.5px solid ${thBorder};color:${thFg};font-weight:600}` +
    `pre{background:${preBg};border:1px solid ${preBorder};padding:.75rem .95rem;border-radius:6px;overflow:auto;font:13px/1.55 ui-monospace,'SF Mono',Menlo,monospace}` +
    `ins{text-decoration:none;border-bottom:1.5px solid ${fg};font-weight:500}del{color:${thFg}}</style>`
  );
}

const CHOICE_REQUESTS = {
  auto: {},
  "html-svg": { to: "html", math: "svg" },
};

const MORE_LABELS = {
  commonmark_x: "CommonMark with extensions",
  confluence: "Confluence page",
  "docusaurus-mdx": "Docusaurus MDX",
  dzslides: "DZSlides",
  html4: "HTML 4",
  html5: "HTML 5",
  "hugo-md": "Hugo Markdown",
  "llm-markdown": "Markdown for language models",
  markdown_github: "Old GitHub Markdown",
  markdown_mmd: "MultiMarkdown",
  markdown_phpextra: "PHP Markdown Extra",
  markdown_strict: "Original Markdown",
  markua: "Markua",
  "mkdocs-md": "MkDocs Markdown",
  "myst-md": "MyST Markdown",
  notion: "Notion page",
  obsidian: "Obsidian Markdown",
  revealjs: "reveal.js slides",
  s5: "S5 slides",
  slideous: "Slideous slides",
  slidy: "Slidy slides",
  "starlight-md": "Starlight Markdown",
};

const HTML_FILE = ["html", "text/html"];
const MARKDOWN_FILE = ["md", "text/markdown"];
const OUTPUT_FILES = {
  html: HTML_FILE,
  html4: HTML_FILE,
  html5: HTML_FILE,
  dzslides: HTML_FILE,
  revealjs: HTML_FILE,
  s5: HTML_FILE,
  slideous: HTML_FILE,
  slidy: HTML_FILE,
  markdown: MARKDOWN_FILE,
  criticmarkup: MARKDOWN_FILE,
  commonmark: MARKDOWN_FILE,
  commonmark_x: MARKDOWN_FILE,
  gfm: MARKDOWN_FILE,
  "hugo-md": MARKDOWN_FILE,
  "llm-markdown": MARKDOWN_FILE,
  markdown_github: MARKDOWN_FILE,
  markdown_mmd: MARKDOWN_FILE,
  markdown_phpextra: MARKDOWN_FILE,
  markdown_strict: MARKDOWN_FILE,
  markua: MARKDOWN_FILE,
  "mkdocs-md": MARKDOWN_FILE,
  "myst-md": MARKDOWN_FILE,
  "starlight-md": MARKDOWN_FILE,
  "docusaurus-mdx": ["mdx", "text/mdx"],
  plain: ["txt", "text/plain"],
  human: ["txt", "text/plain"],
  json: ["json", "application/json"],
  jsonl: ["jsonl", "application/jsonl"],
  sarif: ["sarif", "application/sarif+json"],
  pdf: ["pdf", "application/pdf"],
};

const TEXT_FILE = { md: "markdown", markdown: "markdown", txt: "markdown", html: "html", htm: "html", json: "json" };
const IMPORT_FILES = { confluence: ["html"], notion: ["markdown", "html"], obsidian: ["markdown"] };
const AUTO_RUN_MS = 180;

let weavon = null;
let mode = "convert";
let timer = 0;
let ownInput = false;
let pdfInput = null;
let baseName = "weavon-output";
let output = null;
let previewUrl = null;
let downloadUrl = null;

function setStatus(text, state) {
  ui.status.textContent = text;
  ui.status.dataset.state = state;
  const outputPane = $("pg-pane-output");
  if (outputPane) {
    outputPane.classList.toggle("is-loading", state === "loading");
  }
}

function selectedMode() {
  const tab = ui.modes.querySelector('[aria-selected="true"]');
  return tab ? tab.dataset.mode : "convert";
}

function offers(select, value) {
  return [...select.options].some((option) => option.value === value);
}

function formatOf(choice) {
  return CHOICE_REQUESTS[choice] ? CHOICE_REQUESTS[choice].to : choice;
}

function isHtml(format) {
  return OUTPUT_FILES[format]?.[0] === "html";
}

function readsFile(from, type) {
  return IMPORT_FILES[from]?.includes(type) ?? OUTPUT_FILES[from]?.[0] === OUTPUT_FILES[type][0];
}

function fillPresets() {
  ui.preset.replaceChildren(
    ...PRESETS[mode].flatMap((preset, index) =>
      mode === "convert" && !offers(ui.to, preset.to) ? [] : [new Option(preset.name, String(index))],
    ),
  );
}

function compatName() {
  return `pandoc-${weavon.version().pandoc_version}`;
}

function offerFormats(select, names, compatNames) {
  const more = names.filter((name) => !offers(select, name));
  if (more.length > 0) {
    const group = document.createElement("optgroup");
    group.label = "More formats";
    group.append(...more.map((name) => new Option(MORE_LABELS[name] ?? name, name)));
    select.append(group);
  }
  for (const option of [...select.options]) {
    const format = formatOf(option.value);
    if (format && !names.includes(format)) {
      option.remove();
    } else if (format && !compatNames.includes(format)) {
      option.dataset.native = "true";
    }
  }
}

function syncFormats() {
  const native = weavon.formats();
  const compat = weavon.formats({ compat: compatName() });
  offerFormats(ui.from, native.input, compat.input);
  offerFormats(ui.to, native.output, compat.output);
  if (!native.output.includes("pdf")) {
    [...ui.diffTo.options].find((option) => option.value === "pdf")?.remove();
    fillPresets();
  }
  syncCompat();
}

function clearPdf() {
  pdfInput = null;
  ui.input.readOnly = false;
}

function applyPreset() {
  const preset = PRESETS[mode][Number(ui.preset.value) || 0];
  baseName = "weavon-output";
  if (mode === "diff") {
    ui.old.value = preset.old;
    ui.new.value = preset.new;
    ui.diffTo.value = preset.to;
  } else {
    clearPdf();
    ownInput = false;
    ui.input.value = preset.input;
  }
  if (mode === "convert") {
    ui.from.value = preset.from;
    ui.to.value = preset.to;
    ui.main.checked = Boolean(preset.main);
    syncCompat();
  } else if (mode === "chunk") {
    ui.maxTokens.value = String(preset.maxTokens);
    ui.overlap.value = String(preset.overlap);
  } else if (mode === "lint") {
    ui.lintFormat.value = preset.format;
  }
  run();
}

function clearOutputView() {
  if (previewUrl) {
    URL.revokeObjectURL(previewUrl);
    previewUrl = null;
  }
  ui.pdfFrame.removeAttribute("src");
  ui.htmlFrame.srcdoc = "";
  ui.code.textContent = "";
  ui.code.classList.remove("error");
  ui.meta.textContent = "";
  setView("text");
  setOutput(null);
}

const COMPAT_HINT_DEFAULT = "Pandoc 3.14 compat disables native options such as PDF 1.7 output and PDF input. Uncheck it to run the embedded PDF engine in WebAssembly.";
const COMPAT_HINT_PDF = "Switched output to HTML. PDF 1.7 output needs native mode because Pandoc compat delegates PDF to an external engine.";

function syncCompat() {
  const compat = ui.compat.checked;
  for (const option of [...ui.to.options, ...ui.from.options]) {
    if (option.dataset.native === "true") {
      option.disabled = compat;
    }
  }
  ui.main.disabled = compat;
  if (compat) {
    ui.main.checked = false;
  }
  let switched = "";
  const target = ui.to.selectedOptions[0];
  if (compat && target?.disabled) {
    if (target.value === "pdf") {
      switched = COMPAT_HINT_PDF;
    } else if (formatOf(target.value) !== "html") {
      switched = `Switched output to HTML. ${target.text} output needs native mode.`;
    }
    ui.to.value = "html";
    if (!ui.auto.checked || output?.bytes) {
      clearOutputView();
    }
  } else if (compat && mode === "convert" && output?.bytes) {
    clearOutputView();
  }
  if (compat && ui.from.selectedOptions[0]?.disabled) {
    clearPdf();
    ui.from.value = "markdown";
  }
  if (ui.compatHint) {
    ui.compatHint.textContent = switched || COMPAT_HINT_DEFAULT;
    ui.compatHint.hidden = !(compat && mode === "convert");
  }
  if (switched) {
    announce(switched);
  }
}

function binaryTarget() {
  return (mode === "convert" && ui.to.value === "pdf") || (mode === "diff" && ui.diffTo.value === "pdf");
}

function showMode() {
  mode = selectedMode();
  ui.single.hidden = mode === "diff";
  ui.pair.hidden = mode !== "diff";
  if (pdfInput && mode !== "convert" && mode !== "sniff") {
    clearPdf();
    ownInput = false;
  }
  syncCompat();
  fillPresets();
  if (ownInput && mode !== "diff") {
    run();
  } else {
    applyPreset();
  }
}

function setView(kind) {
  const preview = kind !== "text";
  ui.viewList.hidden = !preview;
  ui.htmlFrame.hidden = kind !== "html";
  ui.pdfFrame.hidden = kind !== "pdf";
  if (!preview) {
    selectTab(ui.viewSource);
  }
}

const PREVIEW_CSP = "<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'; img-src data:; font-src data:;\">";

function withPreviewCsp(html) {
  return `<!doctype html><html><head><meta charset="utf-8">${PREVIEW_CSP}${html}`;
}

function showText(text, kind = "text") {
  ui.code.textContent = text;
  ui.code.classList.remove("error");
  setView(kind);
  if (kind === "html") {
    const page = /<html[\s>]/i.test(text) ? withPreviewCsp(text) : `<!doctype html><meta charset="utf-8">${PREVIEW_CSP}${previewStyle()}${text}`;
    ui.htmlFrame.srcdoc = page;
  }
}

function showPdf(bytes) {
  if (previewUrl) {
    URL.revokeObjectURL(previewUrl);
  }
  previewUrl = URL.createObjectURL(new Blob([bytes], { type: "application/pdf" }));
  const header = new TextDecoder().decode(bytes.subarray(0, 8));
  ui.code.textContent = `Binary output of ${bytes.length.toLocaleString("en-US")} bytes with the header ${header}.\nOpen the preview, or download the file.`;
  ui.code.classList.remove("error");
  ui.pdfFrame.src = previewUrl;
  setView("pdf");
  selectTab(ui.viewPreview);
}

function showError(error) {
  ui.code.textContent = error.message || String(error);
  ui.code.classList.add("error");
  setView("text");
}

function convertRequest() {
  const to = ui.to.value;
  const from = ui.from.value;
  if (from === "pdf" && !pdfInput) {
    throw new Error("Open a PDF file first. Use Open file, or drop the file on the input.");
  }
  const input = from === "pdf" || (from === "auto" && pdfInput) ? pdfInput.bytes : ui.input.value;
  const request = { input, ...(CHOICE_REQUESTS[from] ?? { from }), ...(CHOICE_REQUESTS[to] ?? { to }) };
  if (ui.standalone.checked && to !== "pdf") {
    request.standalone = true;
  }
  if (ui.main.checked) {
    request.mainContent = true;
    request.clean = true;
  }
  if (ui.compat.checked) {
    request.compat = compatName();
  }
  return request;
}

function byteLength(input) {
  return typeof input === "string" ? encoder.encode(input).length : input.length;
}

function operate() {
  if (mode === "convert") {
    const request = convertRequest();
    const bytesIn = byteLength(request.input);
    const format = request.to;
    if (format === "pdf") {
      return { bytesIn, bytes: weavon.convertBytes(request), format };
    }
    return { bytesIn, text: weavon.convert(request), format, kind: isHtml(format) ? "html" : "text" };
  }
  if (mode === "diff") {
    const request = { old: ui.old.value, new: ui.new.value, to: ui.diffTo.value };
    const bytesIn = byteLength(request.old) + byteLength(request.new);
    const result = weavon.diff(request);
    if (result instanceof Uint8Array) {
      return { bytesIn, bytes: result, format: request.to };
    }
    return { bytesIn, text: result, format: request.to, kind: request.to === "html" ? "html" : "text" };
  }
  if (mode === "sniff") {
    const input = pdfInput ? pdfInput.bytes : ui.input.value;
    const format = weavon.sniffFormat(input);
    return {
      bytesIn: byteLength(input),
      text: format === null ? "No signature matched.\n" : `Format: ${format}\n`,
      format: "plain",
    };
  }
  const input = ui.input.value;
  const bytesIn = byteLength(input);
  if (mode === "chunk") {
    const chunks = weavon.chunk({
      input,
      maxTokens: Number(ui.maxTokens.value) || 512,
      overlapTokens: Number(ui.overlap.value) || 0,
    });
    const text = chunks.map((chunk) => JSON.stringify(chunk)).join("\n") + "\n";
    return { bytesIn, text, format: "jsonl", note: `${chunks.length} chunks` };
  }
  const format = ui.lintFormat.value;
  const result = weavon.lint({ input, format });
  return { bytesIn, text: format === "human" ? result || "No findings.\n" : JSON.stringify(result, null, 2) + "\n", format };
}

function setOutput(result) {
  output = result;
  if (downloadUrl) {
    URL.revokeObjectURL(downloadUrl);
    downloadUrl = null;
  }
  const ready = Boolean(result);
  ui.copy.disabled = !ready || Boolean(result?.bytes);
  ui.download.setAttribute("aria-disabled", String(!ready));
  if (!ready) {
    ui.download.removeAttribute("href");
    ui.swap.hidden = mode !== "diff";
    return;
  }
  const [extension, type] = OUTPUT_FILES[result.format] ?? ["txt", "text/plain"];
  downloadUrl = URL.createObjectURL(new Blob([result.bytes ?? result.text], { type }));
  ui.download.href = downloadUrl;
  ui.download.download = `${baseName}.${extension}`;
  ui.swap.hidden = !(mode === "diff" || (mode === "convert" && result.text !== undefined && swapSource()));
}

function pulse() {
  ui.meta.classList.remove("is-fresh");
  void ui.meta.offsetWidth;
  ui.meta.classList.add("is-fresh");
}

function run() {
  clearTimeout(timer);
  if (!weavon) {
    return;
  }
  const start = performance.now();
  try {
    const result = operate();
    const ms = performance.now() - start;
    const bytesOut = result.bytes ? result.bytes.length : encoder.encode(result.text).length;
    if (result.bytes) {
      showPdf(result.bytes);
    } else {
      showText(result.text, result.kind);
    }
    setOutput(result);
    const note = result.note ? `. ${result.note}` : "";
    ui.meta.textContent = `${ms.toFixed(1)} ms on your device in WebAssembly, ${result.bytesIn.toLocaleString("en-US")} bytes in, ${bytesOut.toLocaleString("en-US")} bytes out, offline${note}`;
    pulse();
  } catch (error) {
    setOutput(null);
    ui.meta.textContent = `${(performance.now() - start).toFixed(1)} ms in WebAssembly`;
    showError(error);
  }
}

function schedule() {
  clearTimeout(timer);
  if (!ui.auto.checked || binaryTarget()) {
    return;
  }
  timer = setTimeout(run, AUTO_RUN_MS);
}

function changed() {
  if (ui.auto.checked) {
    run();
  }
}

function swapSource() {
  const format = formatOf(ui.to.value);
  const source = isHtml(format) ? "html" : format;
  return offers(ui.from, source) ? source : null;
}

function swap() {
  if (mode === "diff") {
    [ui.old.value, ui.new.value] = [ui.new.value, ui.old.value];
    run();
    return;
  }
  const from = swapSource();
  if (!output || output.text === undefined || !from) {
    return;
  }
  const previous = ui.from.value;
  clearPdf();
  ownInput = true;
  ui.input.value = output.text;
  ui.from.value = from;
  ui.to.value = previous !== "pdf" && previous !== from && offers(ui.to, previous) ? previous : from === "html" ? "markdown" : "html";
  ui.standalone.checked = false;
  ui.main.checked = false;
  run();
  ui.input.focus();
}

function clearInput() {
  clearPdf();
  ownInput = true;
  baseName = "weavon-output";
  if (mode === "diff") {
    ui.old.value = "";
    ui.new.value = "";
    ui.old.focus();
  } else {
    ui.input.value = "";
    ui.input.focus();
  }
  run();
}

async function openFile(file, target) {
  const name = file.name;
  const extension = name.includes(".") ? name.slice(name.lastIndexOf(".") + 1).toLowerCase() : "";
  try {
    if (extension === "pdf") {
      if (target !== ui.input) {
        throw new Error("Open a PDF in the input of Convert or Sniff.");
      }
      if (mode !== "sniff" && !offers(ui.from, "pdf")) {
        throw new Error("This WebAssembly module does not read PDF files.");
      }
      if (mode !== "convert" && mode !== "sniff") {
        selectTab(ui.modes.querySelector('[data-mode="convert"]'));
      }
      pdfInput = { name, bytes: new Uint8Array(await file.arrayBuffer()) };
      ui.input.value = `${name}\n${pdfInput.bytes.length.toLocaleString("en-US")} bytes of PDF. Weavon reads the file in this page.\nClear the input to type text again.`;
      ui.input.readOnly = true;
      if (mode === "convert") {
        ui.compat.checked = false;
        syncCompat();
        ui.from.value = "pdf";
        if (ui.to.value === "pdf") {
          ui.to.value = "markdown";
        }
      }
    } else {
      const text = await file.text();
      if (target === ui.input) {
        clearPdf();
      }
      target.value = text;
      const from = TEXT_FILE[extension];
      if (mode === "convert" && target === ui.input && from && !readsFile(ui.from.value, from)) {
        ui.from.value = from;
      }
    }
    ownInput = true;
    baseName = name.replace(/\.[^.]+$/, "") || "weavon-output";
    announce(`Opened ${name}`);
    run();
  } catch (error) {
    showError(error);
  }
}

function setupFiles() {
  ui.open.addEventListener("click", () => ui.file.click());
  ui.file.addEventListener("change", () => {
    const [file] = ui.file.files;
    if (file) {
      openFile(file, ui.input);
    }
    ui.file.value = "";
  });
  for (const zone of document.querySelectorAll("[data-drop]")) {
    const target = $(zone.dataset.drop);
    let depth = 0;
    zone.addEventListener("dragenter", (event) => {
      if ([...event.dataTransfer.types].includes("Files")) {
        event.preventDefault();
        depth += 1;
        zone.classList.add("is-dragover");
      }
    });
    zone.addEventListener("dragover", (event) => {
      if ([...event.dataTransfer.types].includes("Files")) {
        event.preventDefault();
        event.dataTransfer.dropEffect = "copy";
      }
    });
    zone.addEventListener("dragleave", () => {
      depth = Math.max(0, depth - 1);
      if (depth === 0) {
        zone.classList.remove("is-dragover");
      }
    });
    zone.addEventListener("drop", (event) => {
      event.preventDefault();
      depth = 0;
      zone.classList.remove("is-dragover");
      const [file] = event.dataTransfer.files;
      if (file) {
        openFile(file, target);
      }
    });
  }
}

async function load() {
  if (window.location.protocol === "file:") {
    setStatus("Serve site/ over HTTP (for example python3 -m http.server -d site) so the browser can load WebAssembly.", "error");
    return;
  }
  setStatus("Loading the WebAssembly module", "loading");
  ui.run.disabled = true;
  const start = performance.now();
  try {
    const response = await fetch("./wasm/weavon_wasm.wasm");
    if (!response.ok) {
      setStatus(`WebAssembly binary missing locally (HTTP ${response.status}). Build weavon-wasm and copy it to site/wasm/weavon_wasm.wasm.`, "error");
      return;
    }
    weavon = await createWeavon(response);
    const info = weavon.version();
    const ms = Math.round(performance.now() - start);
    setStatus(`Weavon ${info.version} ready in ${ms} ms, offline (Pandoc ${info.pandoc_version} compatible)`, "ready");
    syncFormats();
    ui.run.disabled = false;
    run();
  } catch (error) {
    setStatus(`The module did not load. ${error.message}`, "error");
  }
}

ui.modes.addEventListener("tabchange", showMode);
ui.preset.addEventListener("change", applyPreset);
ui.run.addEventListener("click", run);
ui.swap.addEventListener("click", swap);
ui.clear.addEventListener("click", clearInput);
ui.copy.addEventListener("click", () => {
  if (output && output.text !== undefined) {
    copyText(ui.copy, output.text);
  }
});
ui.compat.addEventListener("change", () => {
  syncCompat();
  changed();
});
ui.from.addEventListener("change", () => {
  if (ui.from.value !== "pdf" && ui.from.value !== "auto" && pdfInput) {
    clearPdf();
    ui.input.value = "";
  }
  changed();
});
for (const control of [ui.to, ui.standalone, ui.main, ui.diffTo, ui.lintFormat]) {
  control.addEventListener("change", changed);
}
ui.auto.addEventListener("change", schedule);
for (const control of [ui.input, ui.old, ui.new, ui.maxTokens, ui.overlap]) {
  control.addEventListener("input", () => {
    ownInput = true;
    schedule();
  });
}
window.addEventListener("weavon:theme", () => {
  if (weavon && output && output.kind === "html") {
    showText(output.text, "html");
  }
});
document.addEventListener("keydown", (event) => {
  if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) {
    event.preventDefault();
    run();
  }
});

setupFiles();
showMode();
load();
