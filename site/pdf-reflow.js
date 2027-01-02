// The PDF editor of pdf-reflow.html. It reads a PDF in a worker, lays the text
// out again after each edit, and saves PDF and DOCX copies.
import { host, work } from "./pdf-reflow-worker.js";

const $ = (id) => document.getElementById(`rf-${id}`);
const root = $("app");
const state = root.dataset;
const LIMIT = 32 * 1024 * 1024;
const PART = 1024 * 1024;
const READ = 1;
const OPEN = 2;
const EDIT = 3;
const VIEW = 4;
const PDF = 5;
const DOCX = 6;
const PACK = 7;
const FONT = 8;
const LABELS = [
  "Paragraph", "Heading", "Heading", "Heading", "Heading", "Heading", "Heading", "Footnote",
  "Equation", "Caption", "Table cell", "Header cell", "Quotation", "Code", "List item", "Page text",
];
const TYPES = {
  pdf: "application/pdf",
  docx: "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
};
const narrow = matchMedia("(max-width: 680px)");
const jobUrl = URL.createObjectURL(new Blob([host, "(", work, ")()"], { type: "text/javascript" }));
const samples = new Map();
let module;
let doc = null;
let loading = null;
let generation = 0;
let revision = 0;
let timer;
let zoomed = false;
let paged = false;
let saving = false;
let reading = false;
let shifted = false;

/** Get the engine and the samples from the loader. Resolve when the engine can run. */
function load() {
  const loader = new Worker(new URL("./pdf-reflow-loader.js", import.meta.url), { type: "module" });
  return new Promise((resolve, reject) => {
    loader.onerror = () => reject(new Error("The loader did not start."));
    loader.onmessage = ({ data }) => {
      if (data.engine) resolve(data.engine);
      else if (data.sample) {
        samples.set(data.sample, data.bytes);
        root.querySelector(`[data-sample="${data.sample}"]`).disabled = false;
      } else reject(new Error(data.error));
    };
  });
}

async function boot() {
  module = await load();
  const engine = host(await WebAssembly.instantiate(module, {}));
  const faces = [["Reflow", "400"], ["Reflow", "700"], ["Reflow Symbols", "400"]];
  await Promise.all(
    faces.map(([family, weight], i) => {
      const face = new FontFace(family, engine.run(FONT, i).slice(), { weight });
      document.fonts.add(face);
      return face.load();
    }),
  );
}

function status(kind, text) {
  $("status").dataset.state = kind;
  $("status").textContent = text;
}

function note(message = "", persistent = false) {
  clearTimeout(timer);
  $("notice").hidden = !message;
  $("notice").textContent = message;
  if (message && !persistent) timer = setTimeout(note, 9000);
}

async function feed(worker, file) {
  for (let at = 0; at < file.size; at += PART) {
    const data = await file.slice(at, at + PART).arrayBuffer();
    worker.postMessage({ part: new Uint8Array(data) }, [data]);
  }
}

/** Give one file and one operation to a new worker. */
function job(op, file) {
  const worker = new Worker(jobUrl);
  let stop;
  const result = new Promise((resolve, reject) => {
    const end = () => {
      clearTimeout(deadline);
      worker.terminate();
    };
    stop = (reason) => {
      end();
      reject(new Error(reason));
    };
    const deadline = setTimeout(stop, 15000, "The reader ran out of time. Try a PDF with fewer pages.");
    worker.onerror = (event) => {
      event.preventDefault();
      stop("The reader stopped. Try a PDF with fewer pages.");
    };
    worker.onmessage = ({ data }) => {
      if (data.error) return stop(data.error);
      end();
      resolve(data.result);
    };
    worker.postMessage({ module, op, size: file.size });
    feed(worker, file).catch(() => stop("The PDF changed while it was opening. Try again."));
  });
  return { result, stop };
}

const key = (id, cell) => `${id}/${cell}`;
const swap = (text, at, from, to) => text.slice(0, at) + to + text.slice(at + from.length);

function difference(before, after) {
  const most = Math.min(before.length, after.length);
  let at = 0;
  let end = 0;
  while (at < most && before[at] === after[at]) at++;
  while (end < most - at && before.at(-1 - end) === after.at(-1 - end)) end++;
  return { at, old: before.slice(at, before.length - end), now: after.slice(at, after.length - end) };
}

/** Turn two buttons on or off. The focus never stays on a button that is off. */
function pair(first, second, firstOff, secondOff) {
  const at = document.activeElement;
  if ((at === first && firstOff) || (at === second && secondOff)) {
    const other = at === first ? second : first;
    other.disabled = at === first ? secondOff : firstOff;
    (other.disabled ? $("text") : other).focus({ preventScroll: true });
    shifted = true;
  }
  first.disabled = firstOff;
  second.disabled = secondOff;
}

function fit() {
  if (!doc) return;
  if (reading !== (narrow.matches && !paged)) {
    reading = !reading;
    paint(doc.view);
  }
  $("paper").classList.toggle("is-reading", reading);
  if (narrow.matches) $("zoom").textContent = paged ? "Text view" : "Page view";
  else $("zoom").textContent = zoomed ? "Fit width" : "Zoom in";
  const width = ($("scroll").clientWidth - 28) / 612;
  const factor = zoomed && !narrow.matches ? 1.4 : Math.min(1.35, width);
  $("holder").style.width = reading ? "" : `${612 * factor}px`;
  $("holder").style.height = reading ? "" : `${792 * factor}px`;
  $("paper").style.transform = reading ? "" : `scale(${factor})`;
}

/** Draw a page. A block keeps its button, so an edit changes only what moved. */
function paint(view) {
  doc.view = view;
  const paper = $("paper");
  const width = view.columns === 2 ? 244 : 512;
  let i = 0;
  for (const row of view.rows) {
    const cells = row.cells.length;
    for (const [j, lines] of row.cells.entries()) {
      let button = paper.children[i++];
      if (!button) {
        button = document.createElement("button");
        button.type = "button";
        paper.append(button);
      }
      const place = {
        x: 50 + 268 * row.col + (j * width) / cells,
        y: 60 + row.top,
        w: width / cells,
        h: row.height,
        size: row.size,
        leading: row.leading,
        weight: row.bold ? 700 : 400,
        cells,
      };
      const css = Object.entries(place).map(([name, value]) => `--${name}:${value}`).join(";");
      if (button.dataset.css !== css) button.style.cssText = css;
      button.dataset.css = css;
      button.dataset.row = row.id;
      button.dataset.cell = j;
      const classes = [
        (row.kind === 10 || row.kind === 11) && "is-cell",
        doc.drafts.has(key(row.id, j)) && "is-held",
        row.flow[j] && "is-mixed",
      ].filter(Boolean).join(" ");
      if (button.className !== classes) button.className = classes;
      button.dir = row.flow[j] === 2 ? "rtl" : "ltr";
      const text = lines.join(reading ? "" : "\n");
      if (button.textContent !== text) button.textContent = text;
      if (text.trim()) button.removeAttribute("aria-label");
      else button.setAttribute("aria-label", `Empty ${LABELS[row.kind].toLowerCase()}`);
    }
  }
  while (paper.children.length > i) paper.lastChild.remove();
  $("page").textContent = `Page ${view.page} of ${view.pages}`;
  pair($("prev"), $("next"), view.page === 1, view.page === view.pages);
  mark();
}

function mark() {
  for (const button of $("paper").children) {
    const current = +button.dataset.row === doc.id && +button.dataset.cell === doc.cell;
    button.setAttribute("aria-pressed", String(current));
  }
}

/** Put a block in the editor. A draft that did not fit comes back unchanged. */
function select(id, cell) {
  const row = doc.view.rows.find((r) => r.id === id);
  const draft = doc.drafts.get(key(id, cell));
  doc.id = id;
  doc.cell = cell;
  doc.text = draft ? draft.text : row.cells[cell].join("");
  $("text").value = doc.text;
  $("label").textContent = LABELS[row.kind] + (row.cells.length > 1 ? ` ${cell + 1}` : "");
  $("position").textContent = `${id + 1} of ${doc.view.count}`;
  $("face").textContent = `${row.font || "Unknown font"}, ${row.size} pt`;
  pair($("earlier"), $("later"), id === 0, id === doc.view.count - 1);
  mark();
  report();
}

function say(id, message) {
  $(id).hidden = !message;
  if ($(id).textContent !== message) $(id).textContent = message;
}

function report() {
  const draft = doc.drafts.get(key(doc.id, doc.cell));
  const { lost } = doc.view;
  const count = lost === 1 ? "1 character has" : `${lost} characters have`;
  say("held", draft ? `Your text is kept here and is not on the page yet. ${draft.reason}` : "");
  say("lost", lost ? `${count} no letter shape in the PDF fonts. The PDF shows a square there. DOCX keeps the text.` : "");
  $("text").setAttribute("aria-invalid", String(Boolean(draft)));
  pair($("undo"), $("redo"), !doc.undo.length, !doc.redo.length);
}

function confidence([pages, confirmed, total, images, uncertain, missing]) {
  const share = total ? Math.floor((confirmed * 100) / total) : 0;
  const marks = missing === 1 ? "1 unknown character appears as a square." : `${missing} unknown characters appear as squares.`;
  $("badge").textContent = missing ? "Partial text, review the layout" : `${share}% confirmed, review the layout`;
  $("explain").textContent = [
    missing ? marks : `A second reading confirmed ${confirmed} of ${total} text runs.`,
    pages === 1 ? "The original has 1 page." : `The original has ${pages} pages.`,
    uncertain && "Check the reading order and where blocks start and end.",
    images && (images === 1 ? "1 image is left out." : `${images} images are left out.`),
    "The page and the PDF use substitute fonts. Check symbols, columns, and equations before you share a copy.",
  ].filter(Boolean).join(" ");
  $("confidence").open = Boolean(missing || images) && !narrow.matches;
}

const changed = () => Boolean(doc?.edits.size || doc?.drafts.size);
const leave = () => !changed() || confirm("Close this document and discard the changes in this tab?");

async function openFile(file) {
  if (!file) return;
  if (!file.size || file.size > LIMIT) {
    if (!doc) state.phase = "refused";
    note(file.size ? "This PDF is larger than 32 MiB. Try fewer pages." : "This file is empty. Choose another PDF.", true);
    return;
  }
  if (!leave()) return;
  const token = ++generation;
  const from = document.activeElement;
  loading?.stop("Closed");
  state.phase = "reading";
  $("workspace").inert = true;
  note(`Reading ${file.name} on this device`, true);
  try {
    await ready;
    if (token !== generation) return;
    loading = job(READ, file);
    const packed = await loading.result;
    const engine = host(await WebAssembly.instantiate(module, {}));
    if (token !== generation) return;
    loading = null;
    engine.write(packed);
    const view = engine.json(engine.run(OPEN));
    doc = { name: file.name, packed, engine, edits: new Map(), originals: new Map(), drafts: new Map(), undo: [], redo: [], id: 0, cell: 0 };
    revision = 0;
    $("paper").dataset.revision = "0";
    delete state.edit;
    $("filename").textContent = file.name;
    $("landing").hidden = true;
    $("workspace").hidden = $("workspace").inert = false;
    document.body.classList.add("is-editing");
    confidence(view.info);
    paint(view);
    select(0, 0);
    fit();
    scrollTo({ top: 0, behavior: "instant" });
    $("scroll").scrollTop = 0;
    $("text").focus({ preventScroll: true });
    $("text").setSelectionRange(0, 0);
    note();
    state.phase = "ready";
  } catch (error) {
    if (token !== generation) return;
    loading = null;
    $("workspace").inert = false;
    from?.focus();
    state.phase = "refused";
    note(error.message, true);
  }
}

function closeFile() {
  if (!leave()) return;
  ++generation;
  loading?.stop("Closed");
  doc = loading = null;
  $("workspace").hidden = true;
  $("landing").hidden = false;
  $("paper").replaceChildren();
  $("filename").textContent = $("text").value = "";
  document.body.classList.remove("is-editing");
  delete state.edit;
  state.phase = "idle";
  note();
  $("choose").focus();
}

/** Open the document again and repeat its edits after the engine stopped. */
async function restore() {
  const token = generation;
  const { packed, edits } = doc;
  $("workspace").inert = true;
  try {
    const engine = host(await WebAssembly.instantiate(module, {}));
    if (token !== generation) return;
    engine.write(packed);
    engine.run(OPEN);
    for (const [at, text] of edits) {
      engine.type(text);
      engine.run(EDIT, ...at.split("/").map(Number));
    }
    doc.engine = engine;
    paint(engine.json(engine.run(VIEW, doc.id)));
    select(doc.id, doc.cell);
    note("The editor restarted. Your edits are still here.");
  } catch {
    note("The editor stopped. Copy your text before you close this tab.", true);
  } finally {
    $("workspace").inert = false;
    $("text").focus({ preventScroll: true });
  }
}

/** Send the text of the selected block to the page, or keep it as a draft. */
function put(text) {
  const { id, cell, engine, drafts, edits, originals } = doc;
  const at = key(id, cell);
  const page = doc.view.page;
  if (!originals.has(at)) originals.set(at, doc.text);
  doc.text = text;
  try {
    engine.type(text);
    const start = performance.now();
    const result = engine.run(EDIT, id, cell);
    state.computeMs = String(performance.now() - start);
    drafts.delete(at);
    if (text === originals.get(at)) edits.delete(at);
    else edits.set(at, text);
    state.edit = "done";
    paint(engine.json(result));
    if (page !== doc.view.page) reveal();
  } catch (error) {
    const stopped = error instanceof WebAssembly.RuntimeError;
    drafts.set(at, { text, reason: stopped ? "Change it to try again." : error.message });
    state.edit = "rejected";
    if (stopped) return restore();
    paint(doc.view);
  }
  report();
  $("paper").dataset.revision = String(++revision);
}

/** Whether a change starts where the change of the same kind before it ended. */
function continues(last, kind, grown, caret) {
  const from = {
    insertText: grown > 0 && caret - grown,
    insertCompositionText: grown > 0 && caret - grown,
    deleteContentBackward: grown < 0 && caret - grown,
    deleteContentForward: grown < 0 && caret,
  }[kind];
  return (
    last?.kind === kind && last.id === doc.id && last.cell === doc.cell && last.caret === from &&
    performance.now() - last.time < 1000 && !/\s$/.test(last.now)
  );
}

/** Keep a change for undo. Letters of one word form one step. */
function remember(before, after, kind) {
  const last = doc.undo.at(-1);
  const time = performance.now();
  const caret = $("text").selectionStart;
  if (continues(last, kind, after.length - before.length, caret)) {
    before = swap(before, last.at, last.now, last.old);
    doc.undo.pop();
  }
  const { id, cell } = doc;
  doc.undo.push({ ...difference(before, after), id, cell, kind, caret, time });
  if (doc.undo.length > 500) doc.undo.shift();
  doc.redo = [];
}

function travel(back) {
  const step = (back ? doc.undo : doc.redo).pop();
  if (!step) return;
  (back ? doc.redo : doc.undo).push(step);
  step.kind = "";
  if (step.id !== doc.id || step.cell !== doc.cell) show(step.id, step.cell);
  const [from, to] = back ? [step.now, step.old] : [step.old, step.now];
  const text = swap(doc.text, step.at, from, to);
  const caret = step.at + to.length;
  $("text").value = text;
  $("text").setSelectionRange(caret, caret);
  put(text);
}

function typed(event) {
  if (!doc || event.isComposing) return;
  const box = $("text");
  const text = box.value.replace(/[\0-\x1f\x7f-\x9f]/g, " ");
  if (text !== box.value) {
    const { selectionStart, selectionEnd } = box;
    box.value = text;
    box.setSelectionRange(selectionStart, selectionEnd);
  }
  if (text === doc.text) return;
  remember(doc.text, text, event.inputType || "");
  put(text);
}

function reveal() {
  $("scroll").scrollTop = 0;
  $("paper").querySelector('[aria-pressed="true"]')?.scrollIntoView({ block: "nearest" });
}

function show(id, cell = 0) {
  if (!doc.view.rows.some((r) => r.id === id)) {
    paint(doc.engine.json(doc.engine.run(VIEW, id)));
    $("scroll").scrollTop = 0;
  }
  select(id, cell);
  $("paper").querySelector('[aria-pressed="true"]')?.scrollIntoView({ block: "nearest" });
}

async function download(kind) {
  if (saving) return;
  const from = doc;
  const [draft] = doc.drafts.keys();
  if (draft) {
    show(...draft.split("/").map(Number));
    $("text").focus({ preventScroll: true });
    note(`Block ${doc.id + 1} has text that is not on the page yet. Shorten it or undo it, then save.`);
    return;
  }
  note(`Preparing the ${kind.toUpperCase()} copy`, true);
  saving = true;
  try {
    const file = new Blob([doc.engine.run(PACK)]);
    const data = await job(kind === "pdf" ? PDF : DOCX, file).result;
    if (from !== doc) return;
    const link = document.createElement("a");
    link.href = URL.createObjectURL(new Blob([data], { type: TYPES[kind] }));
    link.download = `${doc.name.replace(/\.pdf$/i, "")}-edited.${kind}`;
    link.click();
    setTimeout(() => URL.revokeObjectURL(link.href), 3000);
    note(`Saved a ${kind.toUpperCase()} copy.`);
  } catch (error) {
    if (from === doc) note(error.message);
  } finally {
    saving = false;
  }
}

/** The place in the text under the pointer, or its end. */
function caretAt({ clientX, clientY, detail }, button) {
  const end = $("text").value.length;
  if (!detail) return end;
  const spot = document.caretPositionFromPoint
    ? document.caretPositionFromPoint(clientX, clientY)
    : document.caretRangeFromPoint(clientX, clientY);
  const node = spot?.offsetNode ?? spot?.startContainer;
  if (!node || node !== button.firstChild) return end;
  return node.data.slice(0, spot.offset ?? spot.startOffset).replaceAll("\n", "").length;
}

$("file").addEventListener("change", (event) => {
  openFile(event.target.files[0]);
  event.target.value = "";
});
for (const id of ["choose", "replace"]) $(id).addEventListener("click", () => $("file").click());
$("close").addEventListener("click", closeFile);
for (const button of root.querySelectorAll("[data-sample]")) {
  const name = button.dataset.sample;
  button.addEventListener("click", () => openFile(new File([samples.get(name)], `${name}.pdf`)));
}
$("paper").addEventListener("click", (event) => {
  const button = event.target.closest("button");
  if (!button) return;
  select(+button.dataset.row, +button.dataset.cell);
  const caret = caretAt(event, button);
  $("text").focus({ preventScroll: true });
  $("text").setSelectionRange(caret, caret);
});
$("text").addEventListener("input", typed);
$("text").addEventListener("compositionend", typed);
$("text").addEventListener("beforeinput", (event) => {
  if (event.inputType !== "historyUndo" && event.inputType !== "historyRedo") return;
  event.preventDefault();
  travel(event.inputType === "historyUndo");
});
addEventListener("keydown", (event) => {
  if (!event.repeat) shifted = false;
  if (shifted) return event.preventDefault();
  const letter = event.key.toLowerCase();
  if (!doc || event.isComposing || event.altKey || !(event.metaKey || event.ctrlKey)) return;
  if (letter !== "z" && letter !== "y") return;
  event.preventDefault();
  travel(letter === "z" && !event.shiftKey);
});
$("undo").addEventListener("click", () => travel(true));
$("redo").addEventListener("click", () => travel(false));
$("pdf").addEventListener("click", () => download("pdf"));
$("docx").addEventListener("click", () => download("docx"));
$("earlier").addEventListener("click", () => show(doc.id - 1));
$("later").addEventListener("click", () => show(doc.id + 1));
$("prev").addEventListener("click", () => show(doc.view.prev));
$("next").addEventListener("click", () => show(doc.view.next));
$("zoom").addEventListener("click", () => {
  if (narrow.matches) paged = !paged;
  else zoomed = !zoomed;
  fit();
});
addEventListener("resize", fit);
narrow.addEventListener("change", fit);
addEventListener("dragover", (event) => {
  event.preventDefault();
  $("veil").hidden = false;
});
addEventListener("dragleave", (event) => {
  if (!event.relatedTarget) $("veil").hidden = true;
});
addEventListener("drop", (event) => {
  event.preventDefault();
  $("veil").hidden = true;
  openFile(event.dataTransfer.files[0]);
});
addEventListener("beforeunload", (event) => {
  if (changed()) event.preventDefault();
});

const ready = boot();
ready.then(
  () => {
    status("ready", "Ready. You can go offline now.");
    state.phase ??= "idle";
  },
  () => {
    status("error", "The editor did not load. Reload the page in a current browser.");
    state.phase = "refused";
  },
);
