// Runs the cases of parity_matrix.py with the Node.js package.
//
// Each line of the input is a case, and each line of the output is its result.

import { readFileSync, writeFileSync } from "node:fs";
import { createInterface } from "node:readline";

import { CancelToken, Document, WeavonError, backend, loadWeavon } from "../../../bindings/node/index.mjs";

const client = await loadWeavon();
const camel = (name) => name.replace(/_([a-z])/g, (_, letter) => letter.toUpperCase());
const bytes = (file) => new Uint8Array(readFileSync(file));
const contents = (files) => Object.fromEntries(Object.entries(files).map(([name, file]) => [name, bytes(file)]));

function filterStep(step) {
  if (step === "add_block") {
    return function add_block(document) {
      document.blocks.push({ t: "Para", c: [{ t: "Str", c: "added" }] });
    };
  }
  return step.wasm === undefined ? step : { ...step, wasm: bytes(step.wasm) };
}

function optionsOf({ options, sources }) {
  const given = Object.fromEntries(Object.entries(options).map(([name, value]) => [camel(name), value]));
  for (const [name, file] of Object.entries(sources)) {
    given[name] = bytes(file);
  }
  for (const name of ["files", "media"]) {
    if (given[name] !== undefined) {
      given[name] = contents(given[name]);
    }
  }
  if (given.referenceDoc !== undefined) {
    given.referenceDoc = bytes(given.referenceDoc);
  }
  if (given.readFile !== undefined) {
    const files = given.readFile;
    given.readFile = (path) => (path in files ? bytes(files[path]) : null);
  }
  if (given.fetch !== undefined) {
    const files = given.fetch;
    given.fetch = (url) => ({ body: bytes(files[url]), contentType: "image/png" });
  }
  if (given.filters !== undefined) {
    given.filters = given.filters.map(filterStep);
  }
  return given;
}

/** Returns the times in ms from a cancel to the end of the call. */
async function cancelTimes(call, runs) {
  await call({});
  const started = performance.now();
  await call({});
  const full = performance.now() - started;
  const times = [];
  for (let run = 0; times.length < runs; run += 1) {
    const token = new CancelToken();
    let cancelledAt;
    const timer = setTimeout(() => {
      cancelledAt = performance.now();
      token.cancel();
    }, (full * ((run % 5) + 1)) / 6);
    try {
      await call({ cancelToken: token });
    } catch (error) {
      if (cancelledAt === undefined) {
        throw error;
      }
      times.push(performance.now() - cancelledAt);
    }
    clearTimeout(timer);
  }
  return { full, times };
}

const OPERATIONS = {
  convert: (options) => client.convertBytes(options),
  document: ({ input, from, to }) => Buffer.from(Document.parse(input, { from }).toFormat(to, { standalone: true })),
  formats: (options) => client.formats(options),
  inspect: (options) => client.inspect(options),
  extract: (options) => client.extract(options),
  check: (options) => client.check(options),
  chunk: (options) => client.chunk(options),
  diff: (options) => client.diff(options),
  lint: (options) => client.lint(options),
  edit: (options) => client.edit(options),
  cancel: ({ runs, ...options }) => cancelTimes((stop) => client.convertBytesAsync({ ...options, ...stop }), runs),
};

for await (const line of createInterface({ input: process.stdin })) {
  const given = JSON.parse(line);
  const result = {};
  try {
    const output = await OPERATIONS[given.operation](optionsOf(given));
    if (output instanceof Uint8Array) {
      writeFileSync(given.output, output);
      result.file = given.output;
    } else {
      result.value = output;
    }
  } catch (error) {
    if (!(error instanceof WeavonError)) {
      throw error;
    }
    Object.assign(result, { code: error.code, message: error.message });
  }
  console.log(JSON.stringify({ ...result, backend: backend() }));
}
