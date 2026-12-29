"use strict";

const get = id => document.getElementById(id);
const preview = get("preview");
const overlay = get("addresses");
const value = get("value");
const decoder = new TextDecoder("utf-8", { fatal: true });
const formats = new Map([["md", "markdown"], ["markdown", "markdown"], ["txt", "plain"],
  ["docx", "docx"], ["pptx", "pptx"], ["xlsx", "xlsx"]]);
let generation = 0;
let current;

function statusText(message, error = false) {
  get("status").classList.toggle("error", error);
  get("status").textContent = message;
}

function tidy() {
  ++generation;
  current?.worker.terminate();
  current = null;
  get("file").value = "";
  get("name").textContent = "Private editor";
  get("start").hidden = false;
  get("desk").hidden = get("actions").hidden = true;
  get("address").textContent = get("range").textContent = get("totals").textContent = "";
  overlay.replaceChildren();
  preview.width = 0;
  value.value = "";
}

function paint() {
  if (!current?.rows.length) return;
  const width = overlay.clientWidth;
  const scale = Math.min(window.devicePixelRatio, 2);
  preview.width = width * scale;
  preview.height = current.rows.length * 64 * scale;
  const ctx = preview.getContext("2d");
  ctx.scale(scale, scale);
  ctx.textBaseline = "middle";
  current.rows.forEach((row, index) => {
    const top = index * 64;
    if (index === current.selected) {
      ctx.fillStyle = "#d1f2e7";
      ctx.fillRect(0, top, width, 64);
      ctx.fillStyle = "#006459";
      ctx.fillRect(0, top, 4, 64);
    }
    ctx.fillStyle = "#486060";
    ctx.font = '13px "Instrument Sans", sans-serif';
    ctx.fillText(row.address.slice(row.address.lastIndexOf("#") + 1), 18, top + 16, width - 36);
    ctx.fillStyle = "#152f31";
    ctx.font = '500 17px "Instrument Sans", sans-serif';
    const label = (row.display || row.text || "Blank").slice(0, 256).replace(/\s+/g, " ");
    let end = label.length;
    while (end && ctx.measureText(label.slice(0, end)).width > width - 52) end -= 1;
    ctx.fillText(label.slice(0, end) + (end < label.length ? "…" : ""), 18, top + 41);
  });
}

function select(index, focus) {
  const row = current.rows[index];
  current.selected = index;
  get("address").textContent = row?.address || "No editable selections on this page.";
  get("cell").hidden = current.from !== "xlsx";
  get("kind").value = row?.kind || "text";
  value.value = row?.text || "";
  value.disabled = get("kind").disabled = get("apply").disabled = !row;
  Array.from(overlay.children).forEach((button, i) => {
    button.tabIndex = index === i ? 0 : -1;
    button.setAttribute("aria-pressed", String(index === i));
  });
  paint();
  if (focus) overlay.children[index]?.focus();
}

function show(view, receipt) {
  const { header, body } = editorFrame(view);
  const rows = JSON.parse(decoder.decode(body));
  const selected = current.rows[current.selected]?.address;
  const moved = receipt?.moves.find(move => move.old === selected)?.new;
  current.revision = header.revision;
  current.rows = rows;
  current.total = header.total;
  get("desk").hidden = false;
  get("prev").disabled = !current.offset;
  get("next").disabled = current.offset + rows.length >= header.total;
  get("range").textContent = rows.length
    ? (current.offset + 1) + " to " + (current.offset + rows.length) + " of " + header.total
    : "No selections";
  overlay.replaceChildren(...rows.map((row, index) => {
    const button = document.createElement("button");
    const label = document.createElement("span");
    label.className = "sr";
    label.textContent = row.address + " " + (row.display || row.text || "Blank");
    button.append(label);
    button.onclick = () => { select(index, false); value.focus(); };
    return button;
  }));
  const index = rows.findIndex(row => row.address === (moved || selected));
  const nearest = receipt ? Math.max(0, Math.min(current.selected, rows.length - 1)) : 0;
  select(index < 0 ? nearest : index, true);
}

function send(change, offset = current.offset) {
  const { worker, source, from, file } = current;
  if (!file) return;
  get("prev").disabled = get("next").disabled = get("save").disabled = true;
  get("kind").disabled = value.disabled = get("apply").disabled = true;
  overlay.inert = true;
  current.file = null;
  worker.postMessage({ generation, source, from, file, change, offset }, [file.buffer]);
  worker.onmessage = ({ data }) => {
    if (generation !== data.generation || current?.worker !== worker) return;
    overlay.inert = false;
    get("save").disabled = false;
    if (data.reason) {
      current.file = data.file;
      const message = decoder.decode(data.reason);
      if (!current.revision) tidy();
      else {
        get("kind").disabled = value.disabled = get("apply").disabled = false;
        get("prev").disabled = !current.offset;
        get("next").disabled = current.offset + current.rows.length >= current.total;
        value.focus();
      }
      statusText(message, true);
      return;
    }
    const result = data.changed ? editorFrame(data.output) : null;
    current.file = result ? result.body : data.output;
    current.offset = offset;
    show(data.view, result?.header.receipt);
    get("totals").textContent = result ? formatTotals(result.header) : "";
    statusText(result ? "Applied. Save a copy to keep the change." : "Choose a passage or cell. Use the arrow keys to move.");
  };
}

function formatTotals(header) {
  const label = text => (text === "" ? "empty" : text);
  const parts = header.formula_deltas.map(
    delta => delta.address + " changed from " + label(delta.before) + " to " + label(delta.after) + ".",
  );
  if (header.formula_deltas_omitted) {
    parts.push(
      header.formula_deltas_omitted +
        " more formula " +
        (header.formula_deltas_omitted === 1 ? "cell" : "cells") +
        " changed.",
    );
  }
  return parts.join(" ");
}

async function openFile(file) {
  if (!file) return;
  const from = formats.get(file.name.split(".").pop().toLowerCase());
  if (!from || file.size > 16 * 1024 * 1024) {
    statusText("Choose a supported file of at most 16 MiB.", true);
    return;
  }
  tidy();
  const ticket = generation;
  get("name").textContent = file.name;
  get("start").hidden = true;
  get("actions").hidden = false;
  get("save").disabled = true;
  statusText("Opening on this device…");
  function fail() {
    if (ticket !== generation) return;
    tidy();
    statusText("Could not open the local editor. Reload the editor and try again.", true);
  }
  try {
    const bytes = new Uint8Array(await file.arrayBuffer());
    if (ticket !== generation) return;
    const worker = new Worker("worker.js");
    worker.onerror = worker.onmessageerror = fail;
    current = { worker, source: file.name, from, file: bytes, rows: [], selected: 0, offset: 0 };
    send();
  } catch {
    fail();
  }
}

overlay.onkeydown = event => {
  const index = current.selected;
  const last = current.rows.length - 1;
  const to = { ArrowUp: Math.max(0, index - 1), ArrowDown: Math.min(last, index + 1), Home: 0, End: last };
  if (Object.hasOwn(to, event.key)) {
    event.preventDefault();
    select(to[event.key], true);
  }
};
get("change").onsubmit = event => {
  event.preventDefault();
  send({ address: current.rows[current.selected].address, expect_sha256: current.revision,
    kind: get("kind").value, new: value.value });
};
value.onkeydown = event => {
  if ((event.ctrlKey || event.metaKey) && event.key === "Enter") {
    event.preventDefault();
    get("change").requestSubmit();
  }
};
get("kind").onchange = () => { if (get("kind").value === "empty") value.value = ""; };
get("prev").onclick = () => send(null, current.offset - 32);
get("next").onclick = () => send(null, current.offset + 32);
get("pick").onclick = () => get("file").click();
get("file").onchange = event => openFile(event.target.files[0]);
get("sample").onclick = () => openFile(new File([
  "# Field notes\n\nAt first light, the terns return.\n\nTwo pairs near the water\n\nA nest in the tall grass",
], "Field notes.md"));
document.ondragover = event => event.preventDefault();
document.ondrop = event => { event.preventDefault(); openFile(event.dataTransfer.files[0]); };
get("close").onclick = () => { tidy(); statusText("Closed."); get("pick").focus(); };
get("save").onclick = () => {
  const link = document.createElement("a");
  link.href = URL.createObjectURL(new Blob([current.file]));
  link.download = current.source;
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 1000);
};
new ResizeObserver(paint).observe(overlay);
document.fonts.ready.then(paint);
window.addEventListener("pagehide", tidy);
if ("serviceWorker" in navigator) {
  navigator.serviceWorker.register("offline.js", { updateViaCache: "all" }).then(() => navigator.serviceWorker.ready).then(() => {
    get("privacy").textContent = "Ready offline";
  }).catch(() => { get("privacy").textContent = "On this device"; });
}
