import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const read = (path) => readFileSync(new URL(path, import.meta.url), "utf8");
const page = read("../../../site/playground.html");
const script = read("../../../site/playground.js").replace(/^import .*;$/gm, "");
const samples = JSON.parse(read("./formats/samples.json"));

class Element extends EventTarget {
  textContent = "";
  hidden = false;
  disabled = false;
  checked = false;
  dataset = {};
  attributes = new Map();
  classes = new Set();
  classList = {
    add: (name) => this.classes.add(name),
    remove: (name) => this.classes.delete(name),
    toggle: (name, on) => this.classList[on ? "add" : "remove"](name),
  };

  setAttribute(name, value) {
    this.attributes.set(name, value);
  }

  removeAttribute(name) {
    this.attributes.delete(name);
  }

  focus() {}

  change() {
    this.dispatchEvent(new Event("change"));
  }
}

class Field extends Element {
  value = "";
}

class Option extends Element {
  selected = false;

  constructor(text, value) {
    super();
    this.text = text;
    this.value = value;
  }

  remove() {
    this.parent.children = this.parent.children.filter((child) => child !== this);
    this.parent.reset();
  }
}

class Parent extends Element {
  children = [];

  append(...children) {
    for (const child of children) {
      child.parent = this;
      this.children.push(child);
    }
    this.reset();
  }

  reset() {}

  replaceChildren(...children) {
    this.children = [];
    this.append(...children);
  }
}

class Select extends Parent {
  get options() {
    return this.children.flatMap((child) => child.children ?? [child]);
  }

  get selectedOptions() {
    return this.options.filter((option) => option.selected);
  }

  get value() {
    return this.selectedOptions[0]?.value ?? "";
  }

  set value(value) {
    const chosen = this.options.find((option) => option.value === value);
    for (const option of this.options) {
      option.selected = option === chosen;
    }
  }

  reset() {
    if (this.selectedOptions.length === 0 && this.options.length > 0) {
      this.options[0].selected = true;
    }
  }
}

function elements() {
  const byId = new Map();
  for (const [, tag, id] of page.matchAll(/<(\w+)[^>]*\bid="([^"]+)"/g)) {
    byId.set(id, tag === "select" ? new Select() : new Field());
  }
  for (const [, id, body] of page.matchAll(/<select id="([^"]+)"[^>]*>(.*?)<\/select>/gs)) {
    for (const [, value, attributes, text] of body.matchAll(/<option value="([^"]*)"([^>]*)>([^<]*)</g)) {
      const option = new Option(text, value);
      if (attributes.includes('data-native="true"')) {
        option.dataset.native = "true";
      }
      byId.get(id).append(option);
    }
  }
  return byId;
}

async function until(done) {
  const end = performance.now() + 10_000;
  while (!done()) {
    assert.ok(performance.now() < end, "the page did not finish in time");
    await new Promise((resolve) => setTimeout(resolve, 5));
  }
}

async function openPage(createWeavon, wasmBytes) {
  const byId = elements();
  const get = (id) => byId.get(id) ?? null;
  const tab = { dataset: { mode: "convert" } };
  get("pg-modes").querySelector = () => tab;
  get("pg-auto").checked = true;
  const document = Object.assign(new EventTarget(), {
    documentElement: { dataset: {} },
    getElementById: get,
    querySelectorAll: () => [],
    createElement: () => new Parent(),
  });
  const scope = {
    createWeavon,
    announce() {},
    copyText() {},
    selectTab() {},
    document,
    window: Object.assign(new EventTarget(), { location: { protocol: "https:" } }),
    fetch: async () => new Response(wasmBytes, { headers: { "content-type": "application/wasm" } }),
    Option,
  };
  new Function(...Object.keys(scope), `"use strict";${script}`)(...Object.values(scope));
  const status = get("pg-status");
  await until(() => status.dataset.state !== "loading");
  assert.equal(status.dataset.state, "ready", status.textContent);
  const setMode = (mode) => {
    tab.dataset.mode = mode;
    get("pg-modes").dispatchEvent(new Event("tabchange"));
  };
  return { get, setMode };
}

const values = (select) => select.options.map((option) => option.value);
const formatsOf = (select, ...extra) => values(select).filter((value) => !extra.includes(value)).sort();

export function playgroundChecks(createWeavon, wasmBytes, core) {
  const open = () => openPage(createWeavon, wasmBytes);
  const native = core.formats();
  const compat = core.formats({ compat: `pandoc-${core.version().pandoc_version}` });

  function output({ get }, name) {
    const code = get("pg-code");
    assert.ok(!code.classes.has("error"), `${name}: ${code.textContent}`);
    assert.equal(get("pg-download").attributes.get("aria-disabled"), "false", `${name} gives no file`);
    return code.textContent;
  }

  return [
    ["the playground offers each format of the module and no other format", async () => {
      const { get } = await open();
      assert.deepEqual(formatsOf(get("pg-from"), "auto"), native.input);
      assert.deepEqual(formatsOf(get("pg-to"), "html-svg"), native.output);
      assert.equal(values(get("pg-diff-to")).includes("pdf"), native.output.includes("pdf"));
      for (const id of ["pg-from", "pg-to"]) {
        const labels = get(id).options.map((option) => option.text);
        assert.equal(new Set(labels).size, labels.length, `${id} has two options with one label`);
        for (const option of get(id).options) {
          assert.notEqual(option.text, option.value, `${option.value} has no label`);
        }
      }
    }],
    ["each playground output converts", async () => {
      const opened = await open();
      const { get } = opened;
      get("pg-from").value = "markdown";
      get("pg-input").value = samples.document;
      for (const to of values(get("pg-to"))) {
        get("pg-to").value = to;
        get("pg-to").change();
        const text = output(opened, to);
        assert.match(text, to === "pdf" ? /%PDF-/ : /lighthouse/i, to);
        assert.equal(get("pg-download").download.endsWith(".txt"), to === "plain", `${to} has a wrong file name`);
      }
    }],
    ["each playground input converts", async () => {
      const opened = await open();
      const { get } = opened;
      for (const from of values(get("pg-from"))) {
        get("pg-to").value = "json";
        if (from === "pdf") {
          const bytes = core.convertBytes({ input: samples.document, from: "markdown", to: "pdf" });
          get("pg-meta").textContent = "";
          get("pg-file").files = [new File([bytes], "report.pdf")];
          get("pg-file").change();
          await until(() => get("pg-meta").textContent !== "");
          assert.equal(get("pg-from").value, "pdf");
        } else {
          const input = samples.inputs[from];
          const format = from === "auto" ? "html" : from;
          get("pg-from").value = from;
          get("pg-from").change();
          get("pg-input").value = input ?? core.convert({ input: samples.document, from: "markdown", to: format });
          get("pg-from").change();
        }
        assert.match(output(opened, from), /lighthouse/i, from);
      }
    }],
    ["each playground example, diff output and lint output works", async () => {
      const opened = await open();
      for (const [mode, id] of [["convert", "pg-preset"], ["diff", "pg-diff-to"], ["lint", "pg-lint-format"]]) {
        opened.setMode(mode);
        const select = opened.get(id);
        assert.ok(select.options.length > 0);
        for (const value of values(select)) {
          select.value = value;
          select.change();
          output(opened, `${mode} ${value}`);
        }
      }
    }],
    ["the playground offers the Pandoc formats in compat mode", async () => {
      const opened = await open();
      const { get } = opened;
      get("pg-from").value = "obsidian";
      get("pg-to").value = "hugo-md";
      get("pg-to").change();
      get("pg-compat").checked = true;
      get("pg-compat").change();
      const enabled = (id) => values({ options: get(id).options.filter((option) => !option.disabled) }).sort();
      assert.deepEqual(enabled("pg-from"), compat.input);
      assert.deepEqual(enabled("pg-to"), compat.output);
      assert.deepEqual([get("pg-from").value, get("pg-to").value], ["markdown", "html"]);
      assert.match(get("pg-compat-hint").textContent, /Hugo/);
      output(opened, "compat");
    }],
  ];
}
