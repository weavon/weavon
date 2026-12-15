import { addCommands, copyText, paletteOpen, selectTab } from "./app.js";
import { clamp, finePointer, isReduced, onSettle } from "./physics.js";
import { fillOutline } from "./feedback.js";
import { collapseDeck, layoutDeck, shuffleDeck } from "./deck.js";

const $ = (selector, scope = document) => scope.querySelector(selector);
const $$ = (selector, scope = document) => [...scope.querySelectorAll(selector)];
const root = document.documentElement;
const fmt = (v, d) => v.toLocaleString("en-US", { minimumFractionDigits: d, maximumFractionDigits: d });
const isDark = () => root.dataset.theme === "dark";
const idle = (fn) => (window.requestIdleCallback ? requestIdleCallback(fn, { timeout: 2000 }) : setTimeout(fn, 600));

for (const button of $$("[data-copy-target]")) {
  button.addEventListener("click", () => {
    const target = $(button.dataset.copyTarget);
    copyText(button, target.textContent);
    if (button.closest("#heroTerm") && !isReduced()) shuffleDeck();
  });
}

function bindRadios(group, onPick) {
  const buttons = $$('[role="radio"]', group);
  const select = (button) => {
    for (const b of buttons) {
      b.setAttribute("aria-checked", String(b === button));
      b.tabIndex = b === button ? 0 : -1;
    }
  };
  select($('[aria-checked="true"]', group));
  for (const button of buttons) {
    button.addEventListener("click", () => {
      select(button);
      onPick(button.dataset.k, button);
    });
  }
  group.addEventListener("keydown", (e) => {
    const i = buttons.indexOf(e.target);
    const next = { ArrowLeft: i - 1, ArrowUp: i - 1, ArrowRight: i + 1, ArrowDown: i + 1, Home: 0, End: buttons.length - 1 }[e.key];
    if (i < 0 || next === undefined) return;
    e.preventDefault();
    const button = buttons[(next + buttons.length) % buttons.length];
    button.focus();
    button.click();
  });
}
const onTab = (list, fn) => list.addEventListener("tabchange", (e) => fn(e.detail.tab));

function showCommand(el, text) {
  el.textContent = text;
  if (isReduced()) return;
  el.animate([{ opacity: 0, transform: "translateY(4px)" }, { opacity: 1, transform: "none" }], { duration: 190, easing: "ease-out" });
}

function installer(list, code, toggle) {
  let asPandoc = false;
  const current = () => $('[aria-selected="true"]', list);
  const render = (animate) => {
    const pd = current().dataset.pd;
    toggle.setAttribute("aria-disabled", pd ? "false" : "true");
    toggle.setAttribute("aria-checked", pd && asPandoc ? "true" : "false");
    const text = pd && asPandoc ? pd : current().dataset.cmd;
    if (animate) {
      showCommand(code, text);
    } else {
      code.textContent = text;
    }
  };
  toggle.addEventListener("click", () => {
    if (current().dataset.pd) {
      asPandoc = !asPandoc;
      render(true);
    }
  });
  onTab(list, () => render(true));
  render(false);
  if (/Windows/.test(navigator.userAgent)) {
    const windows = $('[data-os="windows"]', list);
    if (windows) {
      selectTab(windows);
    }
  }
}
const heroCmd = $("#heroCmd");
installer($('[data-seg="hero"]'), heroCmd, $("#asPandoc"));
installer($('[data-seg="inst"]'), $("#instCmd"), $("#instPd"));

const benchEl = $("#bench");
const BENCH = JSON.parse(benchEl.dataset.bench);
const wl = $("#wl");
const lanesEl = $("#lanes");
const ro = $("#ro");
const roLbl = $("#roLbl");
const lanes = $$(".lane", lanesEl);
const laneBars = lanes.map((lane) => $(".lbar", lane));
const laneVals = lanes.map((lane) => $(".val", lane));
const track0 = $(".track", lanes[0]);
const bench = { mode: "time", w: Number($('[aria-checked="true"]', wl).dataset.i), visible: false, seen: false };
const UNIT = { time: " ms", rss: " MiB", size: " MB" };
const LABEL = { time: "faster than pandoc", rss: "less memory than pandoc", size: "smaller than pandoc" };

function ratio(i, mode) {
  const c = BENCH.cases[i];
  const last = c.r.length - 1;
  if (mode === "time") {
    return c.x;
  }
  if (mode === "rss") {
    return Math.round((c.r[last][1] / c.r[0][1]) * 10) / 10;
  }
  return Math.round((BENCH.size[BENCH.size.length - 1] / BENCH.size[0]) * 10) / 10;
}
function values() {
  if (bench.mode === "size") {
    return BENCH.size.slice();
  }
  const k = bench.mode === "time" ? 0 : 1;
  return BENCH.cases[bench.w].r.map((cell) => (cell ? cell[k] : null));
}

const mrule = document.createElement("div");
mrule.className = "mrule";
mrule.setAttribute("aria-hidden", "true");
const mLabel = document.createElement("span");
mrule.append(mLabel);
lanesEl.append(mrule);
let laneBounds = null;
lanesEl.addEventListener("pointerenter", (e) => {
  if (e.pointerType === "touch" || !finePointer.matches) {
    return;
  }
  const tr = track0.getBoundingClientRect();
  const lr = lanesEl.getBoundingClientRect();
  laneBounds = { tLeft: tr.left, tRight: tr.right, tWidth: tr.width, lLeft: lr.left, lWidth: lr.width };
}, { passive: true });
lanesEl.addEventListener("pointermove", (e) => {
  if (e.pointerType === "touch" || !finePointer.matches) {
    return;
  }
  if (!laneBounds) {
    const tr = track0.getBoundingClientRect();
    const lr = lanesEl.getBoundingClientRect();
    laneBounds = { tLeft: tr.left, tRight: tr.right, tWidth: tr.width, lLeft: lr.left, lWidth: lr.width };
  }
  const { tLeft, tRight, tWidth, lLeft, lWidth } = laneBounds;
  if (e.clientX < tLeft - 8 || e.clientX > tRight + 8) {
    lanesEl.classList.remove("meas");
    return;
  }
  const x = clamp(e.clientX, tLeft, tRight);
  const vals = values();
  const max = Math.max(...vals.filter((v) => v != null));
  const v = ((x - tLeft) / tWidth) * max;
  const labelText = `${fmt(v, bench.mode === "rss" ? 1 : 2)}${UNIT[bench.mode]} · ${fmt(v / vals[0], 1)}× weavon`;
  const estW = labelText.length * 7.8 + 18;
  const lx = x - lLeft;
  mLabel.textContent = labelText;
  mrule.style.transform = `translate3d(${lx.toFixed(1)}px,0,0)`;
  mLabel.style.transform = `translate3d(${clamp(-estW / 2, -lx, lWidth - lx - estW).toFixed(1)}px,0,0)`;
  lanesEl.classList.add("meas");
}, { passive: true });
lanesEl.addEventListener("pointerleave", () => {
  lanesEl.classList.remove("meas");
  laneBounds = null;
}, { passive: true });

const wlAxes = $$(".wl-ax", wl);
function centerWorkload() {
  if (wl.scrollWidth <= wl.clientWidth) return;
  const button = $('[aria-checked="true"]', wl).getBoundingClientRect();
  const list = wl.getBoundingClientRect();
  wl.scrollLeft += button.left - list.left + (button.width - list.width) / 2;
}
function syncList() {
  const axis = wlAxes.find((ax) => ax.dataset.m === bench.mode);
  const top = axis ? Number(axis.dataset.top) : 0;
  wl.classList.toggle("off", !axis);
  wlAxes.forEach((ax) => { ax.hidden = ax !== axis; });
  for (const b of $$("button", wl)) {
    const i = Number(b.dataset.i);
    b.setAttribute("aria-checked", i === bench.w ? "true" : "false");
    b.disabled = !axis;
    b.tabIndex = axis && i === bench.w ? 0 : -1;
    $("[data-r]", b).textContent = axis ? `${fmt(ratio(i, bench.mode), 1)}×` : "";
    $(".wl-v", b).style.setProperty("--r", axis ? (ratio(i, bench.mode) / top).toFixed(4) : "0");
  }
  centerWorkload();
}
function stopRace() {
  for (const bar of laneBars) {
    for (const animation of bar.getAnimations()) animation.cancel();
  }
}

function runRace() {
  stopRace();
  const vals = values();
  const max = Math.max(...vals);
  const { mode, w } = bench;
  const digits = mode === "rss" ? 1 : 2;
  roLbl.textContent = LABEL[mode];
  ro.textContent = `${fmt(ratio(w, mode), 1)}×`;
  vals.forEach((value, i) => {
    const share = value / max;
    const bar = laneBars[i];
    const transform = `scaleX(${share})`;
    bar.style.transform = transform;
    laneVals[i].textContent = fmt(value, digits) + UNIT[mode];
    if (!isReduced() && bench.visible) {
      bar.animate([{ transform: "scaleX(0)" }, { transform }], {
        duration: mode === "time" ? Math.max(110, share * 1100) : 700,
        easing: mode === "time" ? "linear" : "ease-out",
      });
    }
  });
}

bindRadios(wl, (_, button) => {
  bench.w = Number(button.dataset.i);
  centerWorkload();
  runRace();
});
bindRadios($('[data-seg="metric"]'), (k) => {
  bench.mode = k;
  syncList();
  runRace();
});
$("#replay").addEventListener("click", runRace);
onSettle(stopRace);
syncList();
new IntersectionObserver((entries) => {
  for (const e of entries) {
    bench.visible = e.isIntersecting;
    if (!bench.visible) stopRace();
    else if (!bench.seen) {
      bench.seen = true;
      wl.classList.add("drawn");
      runRace();
    }
  }
}).observe(lanesEl);

let pipeArt = null;
const tryTabs = $("#tryTabs");
const tryCmd = $("#tryCmd");
const outKind = () => $(".tab-panel:not([hidden]) .tpane:last-child .pane-h", $("#try")).firstChild.textContent.split(".").pop();
onTab(tryTabs, (tab) => {
  showCommand(tryCmd, $(`#${tab.getAttribute("aria-controls")}`).dataset.cmd);
  pipeArt?.feed();
});

const esc = (s) => s.replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);
function mdInline(s) {
  return esc(s)
    .replace(/`([^`]+)`/g, "<code>$1</code>")
    .replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>")
    .replace(/\*([^*]+)\*/g, "<em>$1</em>");
}
function mdPreview(src) {
  const out = [];
  const lines = src.replace(/\r\n?|\u2028|\u2029/g, "\n").split("\n");
  let i = 0;
  const take = (re) => {
    const items = [];
    while (i < lines.length && re.test(lines[i])) {
      items.push(lines[i++].replace(re, ""));
    }
    return items;
  };
  while (i < lines.length) {
    const line = lines[i];
    const h = /^(#{1,6})[ \t]+([^\n]*)$/.exec(line);
    if (/^```/.test(line)) {
      const buf = [];
      i++;
      while (i < lines.length && !/^```/.test(lines[i])) {
        buf.push(lines[i++]);
      }
      i++;
      out.push(`<pre><code>${esc(buf.join("\n"))}</code></pre>`);
    } else if (h) {
      out.push(`<h${h[1].length}>${mdInline(h[2])}</h${h[1].length}>`);
      i++;
    } else if (/^\s*[-*+]\s+/.test(line)) {
      out.push(`<ul>${take(/^\s*[-*+]\s+/).map((t) => `<li>${mdInline(t)}</li>`).join("")}</ul>`);
    } else if (/^\s*\d+\.\s+/.test(line)) {
      out.push(`<ol>${take(/^\s*\d+\.\s+/).map((t) => `<li>${mdInline(t)}</li>`).join("")}</ol>`);
    } else if (/^>\s?/.test(line)) {
      out.push(`<blockquote><p>${mdInline(take(/^>\s?/).join(" "))}</p></blockquote>`);
    } else if (!line.trim()) {
      i++;
    } else {
      const para = [];
      while (i < lines.length && lines[i].trim() && !/^(#{1,6}[ \t]+|>|\s*[-*+]\s|\s*\d+\.\s|```)/.test(lines[i])) {
        para.push(lines[i++]);
      }
      if (!para.length) {
        para.push(lines[i++]);
      }
      out.push(`<p>${mdInline(para.join(" "))}</p>`);
    }
  }
  return out.join("\n");
}
const wbInput = $("#wb-input");
const wbPreview = $("#wb-preview");
const wbStatus = $("#wb-status");
let workbench = null;
let shownHtml = null;
let wasmState = "idle";
const loadModule = () => (workbench ??= import("./workbench.js"));
async function showPreview(html) {
  const mod = await loadModule();
  shownHtml = html;
  wbPreview.srcdoc = mod.previewDoc(html, wbPreview.dataset[isDark() ? "dark" : "light"]);
}
async function convert() {
  const mod = await loadModule();
  const engine = mod.currentEngine();
  const src = wbInput.value;
  if (!engine) {
    showPreview(mdPreview(src));
    return;
  }
  try {
    const t0 = performance.now();
    const html = engine.convert({ input: src, from: "markdown", to: "html" });
    const ms = performance.now() - t0;
    showPreview(html);
    wbStatus.textContent = `weavon ${engine.version().version} wasm · ${fmt(ms, 2)} ms`;
  } catch {
    wbStatus.textContent = "conversion error";
  }
}
async function startWasm() {
  if (wasmState !== "idle") {
    return;
  }
  wasmState = "loading";
  wbStatus.textContent = "loading wasm";
  pipeArt?.busy(true);
  const mod = await loadModule();
  try {
    await mod.loadWeavon();
    wasmState = "ready";
    convert();
  } catch {
    wasmState = "idle";
    wbStatus.textContent = "js preview";
  }
  pipeArt?.busy(false);
}
let typing = 0;
wbInput.addEventListener("input", () => {
  pipeArt?.nudge();
  pipeArt?.feed();
  startWasm();
  clearTimeout(typing);
  typing = setTimeout(convert, wbInput.value.length > 50000 ? 120 : 0);
});
for (const type of ["focusin", "click"]) {
  $("#try .frame").addEventListener(type, startWasm, { once: true, passive: true });
}
addEventListener("weavon:theme", () => {
  if (shownHtml != null) {
    showPreview(shownHtml);
  } else {
    convert();
  }
});
idle(() => {
  if (root.dataset.theme !== (matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light")) {
    convert();
  }
});

const MODES = JSON.parse($("#modes").dataset.modes);
const modeBody = $("#modeBody");
bindRadios($('[data-seg="mode"]'), (k) => {
  modeBody.replaceChildren(...MODES[k].map(([cmd, result], i) => {
    const line = document.createElement("div");
    line.className = "mline";
    line.style.animationDelay = `${i * 50}ms`;
    const code = document.createElement("code");
    code.textContent = cmd;
    const out = document.createElement("span");
    out.className = "r";
    out.textContent = result;
    line.append(code, out);
    return line;
  }));
});

const srows = $$(".srow");
const rowsEl = $("#rows");
let dioArt = null;
const paperObserver = new IntersectionObserver((entries) => {
  if (!entries.some((e) => e.isIntersecting)) {
    return;
  }
  paperObserver.disconnect();
  import("./paper.js").then((paper) => {
    pipeArt = paper.pipe($("#pipe"), outKind);
    dioArt = paper.diorama($("#dio"), (s) => srows.forEach((r, i) => {
      r.classList.toggle("on", i === s);
      r.setAttribute("aria-pressed", String(i === s));
    }));
    onScroll();
  });
}, { rootMargin: "480px 0px" });
paperObserver.observe($("#try"));
paperObserver.observe($("#spec"));

for (const h of $$(".h2")) {
  const text = h.textContent;
  h.setAttribute("aria-label", text);
  h.replaceChildren(...[...text].map((c, i) => {
    const span = document.createElement("span");
    span.className = "ch";
    span.setAttribute("aria-hidden", "true");
    span.style.setProperty("--i", i);
    span.textContent = c;
    return span;
  }));
}
const reveals = $$(".rv, .h2, .sec-head, #coloGrid");
const revealer = new IntersectionObserver((entries) => {
  for (const e of entries) {
    if (e.isIntersecting) {
      e.target.classList.add("in");
      revealer.unobserve(e.target);
    }
  }
}, { rootMargin: "0px 0px -6% 0px" });
reveals.forEach((el) => revealer.observe(el));

const topbar = $(".topbar");
const bands = $$(".slab").filter((b) => !b.closest(".hero-copy") && b.id !== "modes");
const outline = $("#outline");
const dock = $("#secDock");
const dockLinks = $$("a", dock);
const sections = ["hero", "v03", "bench", "try", "spec", "install"].map((id) => document.getElementById(id));
let activeSection = "";
let topInv = null;
let dockInv = null;

const L = { vh: innerHeight, max: 0, bands: [], sections: [], rowsTop: 0, rowsH: 1, anchor: 0, outlineTop: 0 };
function measureLayout() {
  const sy = scrollY;
  L.vh = innerHeight;
  L.max = Math.max(0, document.documentElement.scrollHeight - L.vh);
  L.bands = bands.map((b) => {
    const r = b.getBoundingClientRect();
    return [r.top + sy, r.bottom + sy];
  });
  L.sections = sections.map((s) => ({ id: s.id, top: s.getBoundingClientRect().top + sy }));
  const rr = rowsEl.getBoundingClientRect();
  L.rowsTop = rr.top + sy;
  L.rowsH = Math.max(1, rr.height);
  const art = $(".spec-art").getBoundingClientRect();
  L.anchor = art.left < rr.left ? L.vh * 0.55 : (L.vh + art.height + topbar.offsetHeight) / 2;
  L.outlineTop = outline.getBoundingClientRect().top + sy;
  laneBounds = null;
}

function setActive(id) {
  if (id === activeSection) {
    return;
  }
  activeSection = id;
  dockLinks.forEach((a) => a.classList.toggle("on", a.dataset.sec === id));
  dock.classList.toggle("at-hero", id === "hero");
}

const overBand = (docY) => L.bands.some(([top, bot]) => top <= docY && bot >= docY);

let ticking = false;
function onScroll() {
  ticking = false;
  const sy = scrollY;
  const vh = L.vh;

  const nextTop = overBand(sy + 28);
  if (nextTop !== topInv) {
    topInv = nextTop;
    topbar.classList.toggle("inv", nextTop);
  }
  const nextDock = overBand(sy + vh - 40);
  if (nextDock !== dockInv) {
    dockInv = nextDock;
    dock.classList.toggle("inv", nextDock);
  }

  collapseDeck(sy, vh);

  dioArt?.progress(((sy + L.anchor - L.rowsTop) / L.rowsH) * srows.length);

  const orTop = L.outlineTop - sy;
  if (orTop < vh + 100 && orTop > -vh) {
    fillOutline(outline, isReduced() ? 1 : clamp((vh - orTop) / (vh * 0.7), 0, 1));
  }

  const probe = sy + vh * 0.45;
  let current = "hero";
  for (const sec of L.sections) {
    if (sec.top <= probe) {
      current = sec.id;
    }
  }
  if (sy >= L.max - 4) {
    current = "install";
  }
  setActive(current);
}

addEventListener("scroll", () => {
  if (!ticking) {
    ticking = true;
    requestAnimationFrame(onScroll);
  }
}, { passive: true });

let resizeTimer = 0;
function relayout() {
  layoutDeck();
  centerWorkload();
  measureLayout();
  onScroll();
}
new ResizeObserver(() => { measureLayout(); onScroll(); }).observe($("main"));
addEventListener("resize", () => {
  clearTimeout(resizeTimer);
  resizeTimer = setTimeout(relayout, 120);
}, { passive: true });
document.fonts?.ready.then(relayout);
addEventListener("load", relayout, { once: true });
document.addEventListener("contentvisibilityautostatechange", () => {
  measureLayout();
  onScroll();
}, { capture: true, passive: true });
onSettle(onScroll);
setActive("hero");
measureLayout();
onScroll();

srows.forEach((row, i) => {
  const select = (behavior) => {
    const y = L.rowsTop + ((i + 0.5) / srows.length) * L.rowsH - L.anchor;
    scrollTo({ top: Math.max(0, y), behavior });
  };
  row.addEventListener("focus", () => {
    if (row.matches(":focus-visible")) select("instant");
  });
  row.addEventListener("click", () => select(isReduced() ? "instant" : "smooth"));
});

const go = (id) => document.getElementById(id)?.scrollIntoView({ behavior: isReduced() ? "auto" : "smooth" });
addCommands([
  ...dockLinks.slice(1).map((a, i) => ({ t: a.getAttribute("aria-label"), k: String(i + 1), f: () => go(a.dataset.sec) })),
  { t: "replay bench", k: "r", f: () => { go("bench"); runRace(); } },
  { t: "shuffle format deck", f: () => { go("hero"); shuffleDeck(); } },
  { t: "copy install command", f: () => copyText($("#heroTerm .copy"), heroCmd.textContent) },
]);
addEventListener("keydown", (e) => {
  const tag = (e.target.tagName || "").toLowerCase();
  if (paletteOpen() || tag === "input" || tag === "textarea" || tag === "select" || e.target.isContentEditable || e.metaKey || e.ctrlKey || e.altKey) {
    return;
  }
  const jumps = { 0: "hero", 1: "v03", 2: "bench", 3: "try", 4: "spec", 5: "install" };
  if (jumps[e.key]) {
    e.preventDefault();
    go(jumps[e.key]);
  } else if (e.key === "r") {
    go("bench");
    runRace();
  }
});
