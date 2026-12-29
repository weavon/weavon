import {
  ResultCode,
  WeavonCore,
  WeavonError,
  WeavonWorker,
  createWeavon,
  createWeavonSync,
} from "../core.mjs";

const isNode = Boolean(globalThis.process?.versions?.node) && import.meta.url.startsWith("file:");
const [fs, nodeModule, workerThreads, nodePath] = isNode
  ? await Promise.all([import("node:fs"), import("node:module"), import("node:worker_threads"), import("node:path")])
  : [];

function invalid(message, options) {
  return new WeavonError(message, ResultCode.INVALID_ARG, options);
}

const isAddon = (loaded) => typeof loaded?.Document === "function" && typeof loaded.requestAsync === "function";

function requireOrNull(require, path) {
  try {
    return require(path);
  } catch {
    return null;
  }
}

function loadAddon(require) {
  const { env, platform, arch } = globalThis.process;
  const path = env.WEAVON_NATIVE_PATH;
  if (path) {
    let loaded;
    try {
      loaded = require(nodePath.resolve(path));
    } catch (cause) {
      throw invalid(`could not load the native addon from WEAVON_NATIVE_PATH (${path}): ${cause.message}`, { cause });
    }
    if (!isAddon(loaded)) {
      throw invalid(`WEAVON_NATIVE_PATH (${path}) did not export a valid Weavon native addon.`);
    }
    return loaded;
  }
  for (const candidate of ["../weavon.node", `../weavon.${platform}-${arch}.node`]) {
    const loaded = requireOrNull(require, candidate);
    if (isAddon(loaded)) {
      return loaded;
    }
  }
  return null;
}

export const addon = isNode ? loadAddon(nodeModule.createRequire(import.meta.url)) : null;

class WeavonNative extends WeavonCore {
  get maxBytes() {
    return addon.maxBytes();
  }

  #request(operation, { body, parts = new Map(), host = null }) {
    return {
      operation,
      body,
      names: [...parts.keys()],
      values: [...parts.values()],
      hooks: host?.hooks ?? 0,
      timeoutMs: host?.remainingMs,
    };
  }

  #answer({ host }) {
    return (...question) => ({ ...host.call(...question), stop: host.stopCode() !== 0 });
  }

  send(operation, call) {
    return addon.request(this.#request(operation, call), this.#answer(call));
  }

  readDocument(options) {
    const call = this.prepare({ ...options, to: "json" });
    const result = addon.Document.parse(this.#request("convert", call), this.#answer(call));
    return call.host.unwrap(result instanceof addon.Document ? { code: ResultCode.OK, data: result } : result);
  }

  async sendAsync(operation, call) {
    const { host } = call;
    const { stopped, clear } = host.watch();
    let cancel = () => {};
    try {
      const started = addon.requestAsync(this.#request(operation, call), (...question) => {
        const failed = () => started.reply({ status: 1, info: "the callback failed" });
        host.callAsync(...question).then(started.reply, failed);
      });
      cancel = started.cancel;
      return await Promise.race([started.promise, stopped]);
    } catch (error) {
      cancel();
      host.unwrap({ code: ResultCode.OK });
      throw error;
    } finally {
      clear();
    }
  }
}

const WASM_PATHS = [
  "../weavon_wasm.wasm",
  "../../../target/wasm32-unknown-unknown/dist/weavon_wasm.wasm",
  "../../../target/wasm32-unknown-unknown/dist-wasm/weavon_wasm.wasm",
  "../../../target/wasm32-unknown-unknown/release/weavon_wasm.wasm",
  "../../../target/wasm32-unknown-unknown/debug/weavon_wasm.wasm",
];

function defaultWasmPath() {
  const path = globalThis.process?.env?.WEAVON_WASM_PATH;
  if (path || !fs) {
    return path;
  }
  const found = WASM_PATHS.map((name) => new URL(name, import.meta.url)).find((url) => fs.existsSync(url));
  if (!found) {
    throw invalid(
      "could not find weavon_wasm.wasm next to the package or in WEAVON_WASM_PATH. " +
        "Give the path, set WEAVON_WASM_PATH, or build the module with " +
        "`cargo build -p weavon-wasm --target wasm32-unknown-unknown --profile dist --features all-formats`.",
    );
  }
  return found;
}

class NodeWasm extends WeavonCore {
  #thread;
  #worker;

  constructor(thread) {
    super();
    this.#thread = thread;
    this.#worker = new WeavonWorker(
      thread.module,
      () => new workerThreads.Worker(new URL("./worker.mjs", import.meta.url)),
    );
  }

  send(operation, call) {
    return this.#thread.send(operation, call);
  }

  sendAsync(operation, call) {
    return (call.host.canStop ? this.#worker : this.#thread).sendAsync(operation, call);
  }
}

export async function loadModule(source) {
  const core = await createWeavon(source);
  return workerThreads ? new NodeWasm(core) : core;
}

let defaultCore = null;

export function getDefaultCore() {
  if (defaultCore !== null) {
    return defaultCore;
  }
  if (addon !== null) {
    defaultCore = new WeavonNative();
  } else {
    const module = new WebAssembly.Module(readWasm());
    defaultCore = new NodeWasm(createWeavonSync(module));
  }
  return defaultCore;
}

export function readWasm(path = defaultWasmPath()) {
  if (!fs) {
    throw invalid("only Node.js reads the module from a file. In a browser, use createWeavon(fetch(url)).");
  }
  try {
    return fs.readFileSync(typeof path === "string" && /^file:\/\//i.test(path) ? new URL(path) : path);
  } catch (error) {
    throw invalid(`could not read the module at ${String(path)}: ${error.message}`, { cause: error });
  }
}
