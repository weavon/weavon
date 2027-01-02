// Shared behavior of each Weavon page: light/dark theme toggle, spring physics,
// magnetic floating navigation, the chapter rail, the quick jump palette,
// sliding segmented controls, copy buttons, comparison chart switchers, and
// smooth FAQ accordions. Every section renders at full opacity immediately.

import { setupField } from "./feedback.js";
import { animateBars, initPhysics, onFrame, onSettle, popElement, spring, stepSprings, wake } from "./physics.js";

const root = document.documentElement;
const reduceMotion = matchMedia("(prefers-reduced-motion: reduce)");
const THEME_KEY = "weavon-theme";

let applyTheme = null;

// Flips the color theme. Where the browser supports view transitions, the new
// theme grows as a circle from the pointer or from the theme button.
export function toggleTheme(origin) {
  if (!applyTheme) {
    return;
  }
  const next = root.dataset.theme === "dark" ? "light" : "dark";
  const flip = () => {
    applyTheme(next, true);
    announce(next === "dark" ? "Dark theme" : "Light theme");
  };
  if (!document.startViewTransition || reduceMotion.matches) {
    flip();
    return;
  }
  const button = document.getElementById("theme-toggle");
  const box = button ? button.getBoundingClientRect() : { left: innerWidth, top: 0, width: 0, height: 0 };
  const x = origin?.clientX || box.left + box.width / 2;
  const y = origin?.clientY || box.top + box.height / 2;
  const radius = Math.hypot(Math.max(x, innerWidth - x), Math.max(y, innerHeight - y));
  document.startViewTransition(flip).ready.then(() => {
    root.animate(
      { clipPath: [`circle(0px at ${x}px ${y}px)`, `circle(${radius}px at ${x}px ${y}px)`] },
      { duration: 700, easing: "cubic-bezier(0.22, 1, 0.36, 1)", pseudoElement: "::view-transition-new(root)" },
    );
  }).catch(() => {});
}

function setupTheme() {
  const button = document.getElementById("theme-toggle");
  const darkQuery = matchMedia("(prefers-color-scheme: dark)");
  const apply = (theme, persist) => {
    root.dataset.theme = theme;
    if (persist) {
      try {
        localStorage.setItem(THEME_KEY, theme);
      } catch {
        // Storage is unavailable.
      }
    }
    if (button) {
      const isDark = theme === "dark";
      button.setAttribute("aria-pressed", String(isDark));
      button.setAttribute("aria-label", isDark ? "Switch to light theme" : "Switch to dark theme");
    }
    window.dispatchEvent(new CustomEvent("weavon:theme", { detail: { theme } }));
  };
  let initial = root.dataset.theme;
  if (initial !== "dark" && initial !== "light") {
    initial = darkQuery.matches ? "dark" : "light";
  }
  apply(initial, false);
  applyTheme = apply;
  if (button) {
    button.addEventListener("click", (event) => toggleTheme(event));
  }
  darkQuery.addEventListener("change", (event) => {
    try {
      if (localStorage.getItem(THEME_KEY)) {
        return;
      }
    } catch {
      // Ignore storage errors.
    }
    apply(event.matches ? "dark" : "light", false);
  });
}

// Header scroll state and spring-damped progress bar are driven by physics.js.

function setupChapters() {
  const nav = document.querySelector(".chapter-nav");
  if (!nav || !("IntersectionObserver" in window)) {
    return;
  }
  const strip = nav.querySelector(".chapter-links");
  const links = [...nav.querySelectorAll('a[href^="#"]')];
  const byId = new Map(links.map((a) => [a.getAttribute("href").slice(1), a]));
  const targets = [...byId.keys()].map((id) => document.getElementById(id)).filter(Boolean);
  const order = new Map(targets.map((el, index) => [el, index]));
  const seen = new Set();
  let active = null;
  const setActive = (link) => {
    if (!link || link === active) {
      return;
    }
    active?.removeAttribute("aria-current");
    active = link;
    active.setAttribute("aria-current", "true");
    if (strip.scrollWidth > strip.clientWidth) {
      strip.scrollTo({ left: Math.max(0, link.parentElement.offsetLeft - 24), behavior: reduceMotion.matches ? "auto" : "smooth" });
    }
  };
  const io = new IntersectionObserver((entries) => {
    for (const entry of entries) {
      if (entry.isIntersecting) {
        seen.add(entry.target);
      } else {
        seen.delete(entry.target);
      }
    }
    let first = null;
    for (const el of seen) {
      if (!first || order.get(el) < order.get(first)) {
        first = el;
      }
    }
    if (first) {
      setActive(byId.get(first.id));
    }
  }, { rootMargin: "-18% 0px -72% 0px" });
  targets.forEach((el) => io.observe(el));
}

// Quick jump: every page, every guide, the sections of this page, and the
// commands a page script adds with addCommands().
const pageCommands = [];
export function addCommands(list) {
  pageCommands.push(...list);
}

let pal = null;
export function paletteOpen() {
  return Boolean(pal?.open);
}

const PALETTE_PAGES = [
  ["./", "Overview"],
  ["./playground.html", "Playground"],
  ["./benchmarks.html", "Benchmarks"],
  ["./dashboard.html", "Compatibility"],
  ["./proof.html", "Proof"],
  ["./install.html", "Install"],
  ["./pdf-reflow.html", "PDF editor", "reflow offline pdf"],
  ["./pandoc-rust.html", "Pandoc in Rust"],
  ["./weavon-vs-carta.html", "Weavon vs Carta"],
  ["./weavon-vs-ferrodoc.html", "Weavon vs ferrodoc"],
  ["./docx-to-markdown.html", "DOCX to Markdown"],
  ["./pdf-to-markdown-rust.html", "PDF to Markdown"],
  ["./markitdown-alternative.html", "MarkItDown alternative"],
  ["./weavon-mcp.html", "Weavon MCP"],
  ["./weavon-lsp.html", "Weavon LSP"],
  ["./pandoc-replacement.html", "Migration guide"],
  ["./faster-pandoc.html", "Performance deep dive"],
  ["./better-pandoc.html", "Native workflows"],
  ["./pandoc-vs-weavon.html", "Compare tools"],
  ["./best-pandoc-alternative.html", "Alternatives"],
  ["./markdown-to-pdf-without-latex.html", "PDF without LaTeX"],
  ["./embedded-pdf.html", "Embedded PDF"],
  ["./llm-rag-pipeline.html", "LLM and RAG"],
  ["./pandoc-lua-filters-rust.html", "Lua filters"],
  ["./docx-diff-tracked-changes.html", "Word DOCX diff"],
  ["./pandoc-server-rust.html", "HTTP server"],
  ["./pandoc-wasm-browser.html", "Browser WebAssembly"],
  ["./pandoc-python-node-bindings.html", "Python and Node"],
  ["./privacy.html", "Privacy"],
  ["https://github.com/weavon/weavon", "GitHub"],
];

function setupPalette() {
  pal = document.getElementById("pal");
  if (!pal) {
    return;
  }
  const input = document.getElementById("palIn");
  const list = document.getElementById("palList");
  const here = new URL(location.href).pathname.split("/").pop() || "index.html";
  const sourcePages = pal.dataset.pages ? JSON.parse(pal.dataset.pages) : PALETTE_PAGES;
  const pages = sourcePages
    .filter(([href]) => (href === "./" ? "index.html" : href.replace("./", "")) !== here)
    .map(([href, label, terms = ""]) => ({
      t: label,
      q: `${label} ${terms}`.toLowerCase(),
      g: "Pages",
      f: () => { location.href = href; },
    }));
  const go = (el) => el.scrollIntoView({ behavior: reduceMotion.matches ? "auto" : "smooth", block: "start" });
  const sections = document.body.classList.contains("home")
    ? []
    : [...document.querySelectorAll("main section[id]")]
      .map((el) => ({ el, h: el.querySelector(":scope > h2, :scope > .container > h2, .race-h") }))
      .filter(({ h }) => h && h.textContent.trim())
      .map(({ el, h }) => ({ t: h.firstChild.textContent.trim(), g: "On this page", f: () => go(el) }));
  const base = [{ t: "Switch light and dark", g: "Commands", k: "d", f: () => toggleTheme() }];
  let items = [];
  let selected = 0;

  const all = () => [...pageCommands.map((c) => ({ g: "This page", ...c })), ...sections, ...base, ...pages];
  const render = () => {
    const q = input.value.trim().toLowerCase();
    const words = q.split(/\s+/).filter(Boolean);
    items = all().filter((c) => words.every((w) => (c.q || c.t.toLowerCase()).includes(w)));
    selected = Math.min(selected, Math.max(0, items.length - 1));
    const rows = [];
    let group = null;
    items.forEach((c, i) => {
      if (!q && c.g !== group) {
        group = c.g;
        const head = document.createElement("li");
        head.className = "pal-group";
        head.setAttribute("role", "presentation");
        head.textContent = group;
        rows.push(head);
      }
      const li = document.createElement("li");
      const b = document.createElement("button");
      b.type = "button";
      b.setAttribute("role", "option");
      b.setAttribute("aria-selected", i === selected ? "true" : "false");
      const label = document.createElement("span");
      label.textContent = c.t;
      b.append(label);
      if (c.k) {
        const key = document.createElement("kbd");
        key.textContent = c.k;
        b.append(key);
      } else if (q) {
        const tag = document.createElement("span");
        tag.className = "pal-k";
        tag.textContent = c.g;
        b.append(tag);
      }
      b.addEventListener("click", () => run(c));
      b.addEventListener("pointermove", (e) => {
        if (e.pointerType === "touch") {
          return;
        }
        if (selected !== i) {
          selected = i;
          mark();
        }
      }, { passive: true });
      li.append(b);
      rows.push(li);
    });
    list.replaceChildren(...rows);
  };
  const mark = () => {
    list.querySelectorAll('[role="option"]').forEach((b, i) => {
      b.setAttribute("aria-selected", i === selected ? "true" : "false");
      if (i === selected) {
        b.scrollIntoView({ block: "nearest" });
      }
    });
  };
  const open = () => {
    if (pal.open) {
      return;
    }
    input.value = "";
    selected = 0;
    render();
    pal.showModal();
    input.focus();
  };
  const run = (c) => {
    pal.close();
    c.f();
  };
  input.addEventListener("input", () => {
    selected = 0;
    render();
  });
  input.addEventListener("keydown", (e) => {
    const count = Math.max(1, items.length);
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      selected = (selected + (e.key === "ArrowDown" ? 1 : -1) + count) % count;
      mark();
    } else if (e.key === "Enter" && items[selected]) {
      e.preventDefault();
      run(items[selected]);
    }
  });
  pal.addEventListener("click", (e) => {
    if (e.target === pal) {
      pal.close();
    }
  });
  document.getElementById("palBtn")?.addEventListener("click", open);
  addEventListener("keydown", (e) => {
    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") {
      e.preventDefault();
      if (pal.open) {
        pal.close();
      } else {
        open();
      }
      return;
    }
    const tag = (e.target.tagName || "").toLowerCase();
    if (pal.open || e.metaKey || e.ctrlKey || e.altKey || tag === "input" || tag === "textarea" || tag === "select" || e.target.isContentEditable) {
      return;
    }
    if (e.key === "/") {
      e.preventDefault();
      open();
    } else if (e.key === "d") {
      toggleTheme();
    }
  });
}

const ACTIVE_ATTRS = ["aria-selected", "aria-checked", "aria-pressed"];

const LEAD = { k: 640, d: 32 };
const TRAIL = { k: 300, d: 25 };
const pills = new WeakMap();
const livePills = new Set();

function paintPill(p) {
  const [l, r, y, h] = p.springs.map((s) => s.x);
  const stretch = Math.max(0, r - l - (p.springs[1].t - p.springs[0].t)) / Math.max(1, r - l);
  const squash = h * Math.min(0.12, stretch * 0.5);
  const width = Math.max(0, r - l);
  p.pill.style.transform = `translate(${l.toFixed(2)}px, ${(y + squash / 2).toFixed(2)}px) scale(${width / p.width}, ${(h - squash) / p.height})`;
}

onFrame((dt) => {
  for (const p of livePills) {
    if (!stepSprings(p.springs, dt, 0.05)) {
      livePills.delete(p);
    }
    paintPill(p);
  }
  return livePills.size > 0;
});

onSettle(() => {
  for (const p of livePills) {
    for (const s of p.springs) {
      s.x = s.t;
      s.v = 0;
    }
    paintPill(p);
  }
  livePills.clear();
});

export function placeSegPill(group) {
  const pill = group.querySelector(":scope > .seg-pill, :scope > .tab-indicator");
  const active = [...group.querySelectorAll("button")].find((btn) =>
    ACTIVE_ATTRS.some((attr) => btn.getAttribute(attr) === "true"),
  );
  if (!pill || !active || !active.offsetWidth || !active.offsetHeight) {
    if (pill) {
      pill.style.opacity = "0";
      livePills.delete(pills.get(pill));
      pills.delete(pill);
    }
    return;
  }
  pill.style.opacity = "1";
  const target = [active.offsetLeft, active.offsetLeft + active.offsetWidth, active.offsetTop, active.offsetHeight];
  let p = pills.get(pill);
  if (!p) {
    p = { pill, active, springs: target.map((v) => spring(v)) };
    pills.set(pill, p);
  }
  p.width = active.offsetWidth;
  p.height = active.offsetHeight;
  pill.style.width = `${p.width}px`;
  pill.style.height = `${p.height}px`;
  const [left, right] = p.springs;
  const glide = !reduceMotion.matches && visibleGroups.has(group) && (p.active !== active || livePills.has(p));
  const forward = target[0] > left.x;
  for (const [s, k] of [[left, forward ? TRAIL : LEAD], [right, forward ? LEAD : TRAIL]]) {
    s.k = k.k;
    s.d = k.d;
  }
  p.springs.forEach((s, i) => {
    s.t = target[i];
    if (!glide) {
      s.x = s.t;
      s.v = 0;
    }
  });
  p.active = active;
  if (glide) {
    livePills.add(p);
    wake();
  } else {
    livePills.delete(p);
  }
  paintPill(p);
}

const visibleGroups = new WeakSet();
const groupObserver = new IntersectionObserver((entries) => {
  for (const { target, isIntersecting } of entries) {
    if (isIntersecting) visibleGroups.add(target);
    else visibleGroups.delete(target);
    placeSegPill(target);
  }
});

function attachSegPill(group) {
  if (group.dataset.pill === "on") {
    return;
  }
  group.dataset.pill = "on";
  groupObserver.observe(group);
  const pill = document.createElement("span");
  pill.className = "seg-pill tab-indicator";
  pill.setAttribute("aria-hidden", "true");
  group.prepend(pill);
  group.classList.add("has-indicator");
  placeSegPill(group);
  requestAnimationFrame(() =>
    requestAnimationFrame(() => {
      placeSegPill(group);
      group.classList.add("pill-ready");
      pill.classList.add("is-live");
    }),
  );
  if ("MutationObserver" in window) {
    new MutationObserver(() => placeSegPill(group)).observe(group, {
      subtree: true,
      childList: true,
      attributes: true,
      attributeFilter: ACTIVE_ATTRS,
    });
  }
  if ("ResizeObserver" in window) {
    new ResizeObserver(() => placeSegPill(group)).observe(group);
  }
  group.addEventListener("scroll", () => placeSegPill(group), { passive: true });
}

export function selectTab(tab, { focus = false } = {}) {
  const list = tab.closest('[role="tablist"]');
  for (const other of list.querySelectorAll('[role="tab"]')) {
    const selected = other === tab;
    other.setAttribute("aria-selected", String(selected));
    other.tabIndex = selected ? 0 : -1;
    const controls = other.getAttribute("aria-controls");
    if (controls) {
      const panel = document.getElementById(controls);
      if (panel && !panel.hasAttribute("data-shared-panel") && panel.id !== "wb-out-panel") {
        panel.removeAttribute("data-init-hidden");
        panel.hidden = !selected;
      }
    }
  }
  if (focus) {
    tab.focus();
  }
  placeSegPill(list);
  list.dispatchEvent(new CustomEvent("tabchange", { detail: { tab }, bubbles: true }));
}

function setupTabs() {
  for (const group of document.querySelectorAll(".seg, .tab-list, [role='tablist']")) {
    attachSegPill(group);
  }
  for (const list of document.querySelectorAll('[role="tablist"]')) {
    const tabs = [...list.querySelectorAll('[role="tab"]')];
    const current = tabs.find((tab) => tab.getAttribute("aria-selected") === "true") ?? tabs[0];
    for (const tab of tabs) {
      tab.addEventListener("click", () => selectTab(tab));
    }
    list.addEventListener("keydown", (event) => {
      const index = tabs.indexOf(document.activeElement);
      if (index < 0) {
        return;
      }
      const moves = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 };
      let next = null;
      if (event.key in moves) {
        next = tabs[(index + moves[event.key] + tabs.length) % tabs.length];
      } else if (event.key === "Home") {
        next = tabs[0];
      } else if (event.key === "End") {
        next = tabs[tabs.length - 1];
      }
      if (next) {
        event.preventDefault();
        selectTab(next, { focus: true });
      }
    });
    if (current) {
      selectTab(current);
    }
  }
}

const ICON_ATTRS = 'viewBox="0 0 24 24" aria-hidden="true"';
const ICON_COPY =
  `<svg class="icon icon-copy" ${ICON_ATTRS}><rect x="8.5" y="8.5" width="11" height="11" rx="2.5"/>` +
  '<path d="M15.5 8.5v-2a2 2 0 0 0-2-2h-7a2 2 0 0 0-2 2v7a2 2 0 0 0 2 2h2"/></svg>';
const ICON_CHECK = `<svg class="icon icon-check" ${ICON_ATTRS}><path d="M5 12.5l4.5 4.5L19 7.5"/></svg>`;
const COPIED_MS = 1800;

let announcer = null;

export function announce(message) {
  if (!announcer) {
    announcer = document.createElement("p");
    announcer.id = "live-region";
    announcer.className = "visually-hidden";
    announcer.setAttribute("role", "status");
    document.body.append(announcer);
  }
  announcer.textContent = "";
  requestAnimationFrame(() => {
    announcer.textContent = message;
  });
}

async function writeClipboard(text) {
  if (navigator.clipboard && window.isSecureContext) {
    try {
      await navigator.clipboard.writeText(text);
      return true;
    } catch {
      // Fallback below.
    }
  }
  const area = document.createElement("textarea");
  area.value = text;
  area.setAttribute("readonly", "");
  area.style.position = "fixed";
  area.style.opacity = "0";
  document.body.append(area);
  area.select();
  let done = false;
  try {
    done = document.execCommand("copy");
  } catch {
    done = false;
  }
  area.remove();
  return done;
}

export async function copyText(button, text) {
  const label = button.querySelector(".copy-label");
  const done = await writeClipboard(text);
  clearTimeout(Number(button.dataset.copyTimer) || 0);
  if (!label) {
    button.dataset.label ??= button.getAttribute("aria-label") ?? "";
  } else {
    button.dataset.label ??= label.textContent;
  }
  const message = done ? "Copied" : "Select the text and copy it";
  if (done) {
    button.dataset.copied = "";
    popElement(button, 4.0);
  }
  if (label) {
    label.textContent = message;
  } else {
    button.setAttribute("aria-label", message);
  }
  announce(message);
  const timer = setTimeout(() => {
    delete button.dataset.copied;
    if (label) {
      label.textContent = button.dataset.label;
    } else {
      button.setAttribute("aria-label", button.dataset.label);
    }
  }, COPIED_MS);
  button.dataset.copyTimer = String(timer);
}

function setupCopy() {
  for (const button of document.querySelectorAll("[data-copy]")) {
    button.addEventListener("click", () => {
      const code = button.closest(".command")?.querySelector("pre code");
      if (code) {
        copyText(button, code.textContent);
      }
    });
  }
  // Clicking the command text inside an install pill copies it as one Fitts target.
  for (const cmd of document.querySelectorAll(".install-cmd")) {
    cmd.addEventListener("click", (event) => {
      if (event.target.closest("button")) {
        return;
      }
      const selection = window.getSelection?.();
      if (selection && String(selection).length > 0) {
        return;
      }
      const code = cmd.querySelector("pre code");
      const button = cmd.querySelector("[data-copy]");
      if (code && button) {
        copyText(button, code.textContent);
      }
    });
  }
}

function setupCodeBlocks() {
  for (const code of document.querySelectorAll("pre > code")) {
    const pre = code.parentElement;
    if (pre.closest(".command, .tool, .code-block, .terminal, .desk-out, .wb-pane")) {
      continue;
    }
    const block = document.createElement("div");
    block.className = "code-block";
    pre.replaceWith(block);
    block.append(pre);
    const button = document.createElement("button");
    button.type = "button";
    button.className = "copy-button";
    button.setAttribute("aria-label", "Copy the code");
    button.innerHTML = ICON_COPY + ICON_CHECK;
    button.addEventListener("click", () => copyText(button, code.textContent));
    block.append(button);
  }
}

function setupCharts() {
  for (const chart of document.querySelectorAll("[data-compare]")) {
    const select = chart.querySelector("[data-compare-case]");
    const field = select.closest(".compare-case");
    const list = chart.querySelector('[role="tablist"]');
    const show = (animate = false) => {
      const tab = list.querySelector('[aria-selected="true"]');
      const byCase = tab.hasAttribute("data-by-case");
      field.hidden = !byCase;
      const panel = document.getElementById(tab.getAttribute("aria-controls"));
      for (const group of panel.querySelectorAll(".compare-group")) {
        group.removeAttribute("data-init-hidden");
        group.hidden = byCase && group.dataset.case !== select.value;
      }
      if (animate) {
        animateBars(panel);
      }
    };
    list.addEventListener("tabchange", () => show(true));
    select.addEventListener("change", () => show(true));
    show(false);
  }
}

function setupFaq() {
  for (const item of document.querySelectorAll("details.faq-item")) {
    const summary = item.querySelector("summary");
    const answer = item.querySelector(".faq-answer");
    if (!summary || !answer) {
      continue;
    }
    if (item.open) {
      item.classList.add("is-open");
    }
    summary.addEventListener("click", (event) => {
      event.preventDefault();
      if (!item.open) {
        item.open = true;
        requestAnimationFrame(() => requestAnimationFrame(() => item.classList.add("is-open")));
        return;
      }
      item.classList.remove("is-open");
      if (reduceMotion.matches) {
        item.open = false;
        return;
      }
      const done = () => {
        if (!item.classList.contains("is-open")) {
          item.open = false;
        }
      };
      answer.addEventListener("transitionend", done, { once: true });
      setTimeout(done, 380);
    });
  }
}

// On a narrow screen the main navigation scrolls sideways. Centre the link of
// the current page in the bar, and drop the fade at the end of the bar.
function setupNavScroll() {
  const nav = document.querySelector(".site-nav");
  if (!nav) return;
  const markEnd = () => nav.toggleAttribute("data-end", nav.scrollLeft + nav.clientWidth >= nav.scrollWidth - 1);
  const current = nav.querySelector('[aria-current="page"]');
  if (current && nav.scrollWidth > nav.clientWidth) {
    const bar = nav.getBoundingClientRect();
    const link = current.getBoundingClientRect();
    nav.scrollLeft += link.left + link.width / 2 - (bar.left + bar.width / 2);
  }
  markEnd();
  nav.addEventListener("scroll", markEnd, { passive: true });
  addEventListener("resize", markEnd, { passive: true });
}

// iOS Safari applies :active styles only when a touch listener exists.
addEventListener("touchstart", () => {}, { passive: true });
document.addEventListener("focusin", ({ target }) => {
  if (!target.matches(":focus-visible")) return;
  if (target.closest(".nav")) {
    target.scrollIntoView({ block: "nearest", inline: "nearest", behavior: "instant" });
    return;
  }
  if (!target.closest("main, footer") || target.matches(".srow")) return;
  const box = target.getBoundingClientRect();
  const padding = getComputedStyle(root);
  const top = parseFloat(padding.scrollPaddingTop) + parseFloat(getComputedStyle(target).scrollMarginTop);
  const bottom = innerHeight - parseFloat(padding.scrollPaddingBottom);
  if (box.top < top || box.bottom > bottom) {
    target.scrollIntoView({ block: "center", inline: "nearest", behavior: "instant" });
  }
});
setupTheme();
setupNavScroll();
setupChapters();
setupPalette();
setupTabs();
setupCopy();
setupCodeBlocks();
setupCharts();
setupFaq();
initPhysics();
setupField();
