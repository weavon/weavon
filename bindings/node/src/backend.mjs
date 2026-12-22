// The two backends of the package. `WeavonNative` sends each request to the
// Node-API addon, and `NodeWasm` sends the same request to the WebAssembly
// module.

import {
  CancelToken as WasmCancelToken,
  ResultCode,
  WeavonCore,
  WeavonError,
  WeavonWorker,
  createWeavon,
  createWeavonSync,
} from "../core.mjs";

const isNode = Boolean(globalThis.process?.versions?.node) && import.meta.url.startsWith("file:");
const [fs, nodeModule, workerThreads] = isNode
  ? await Promise.all([import("node:fs"), import("node:module"), import("node:worker_threads")])
  : [];

function invalid(message, options) {
  return new WeavonError(message, ResultCode.INVALID_ARG, options);
}

// ---------------------------------------------------------------------------
// The Node-API addon

const isAddon = (loaded) => typeof loaded?.Document === "function" && typeof loaded.requestAsync === "function";

function loadAddon(require) {
  const { env, platform, arch } = globalThis.process;
  const path = env.WEAVON_NATIVE_PATH;
  if (path) {
    let loaded;
    try {
      loaded = require(path);
    } catch (cause) {
      throw invalid(`could not load the native addon from WEAVON_NATIVE_PATH (${path}): ${cause.message}`, { cause });
    }
    if (!isAddon(loaded)) {
      throw invalid(`WEAVON_NATIVE_PATH (${path}) did not export a valid Weavon native addon.`);
    }
    return loaded;
  }
  for (const candidate of ["../weavon.node", `../weavon.${platform}-${arch}.node`]) {
    try {
      const loaded = require(candidate);
      if (isAddon(loaded)) {
        return loaded;
      }
    } catch {
      // The package has no addon for this platform.
    }
  }
  return null;
}

/** The loaded addon, or `null`. */
export const addon = isNode ? loadAddon(nodeModule.createRequire(import.meta.url)) : null;

/** Stops the calls that get it as `cancelToken`. */
export const CancelToken = addon?.CancelToken ?? WasmCancelToken;

/** The operations on the Node-API addon. */
class WeavonNative extends WeavonCore {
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

  #token(host) {
    return host?.cancelToken instanceof CancelToken ? host.cancelToken : new CancelToken();
  }

  send(operation, call) {
    const { host } = call;
    const token = this.#token(host);
    return addon.request(this.#request(operation, call), token, (hook, argument, payload) => {
      const reply = host.call(hook, argument, payload);
      if (host.poll() !== 0) {
        token.cancel();
      }
      return reply;
    });
  }

  /** Runs one operation in a thread of the addon. A stop does not wait for that thread. */
  async sendAsync(operation, call) {
    const { host } = call;
    const token = this.#token(host);
    const { stopped, clear } = host.watch();
    try {
      const { promise, reply } = addon.requestAsync(
        this.#request(operation, call),
        token,
        (hook, argument, payload) => void host.callAsync(hook, argument, payload).then(reply),
      );
      return await Promise.race([promise, stopped]);
    } catch (error) {
      token.cancel();
      host.finish({ code: ResultCode.OK });
      throw error;
    } finally {
      clear();
    }
  }
}

// ---------------------------------------------------------------------------
// The WebAssembly module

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

/** The operations on the module. A call that can stop runs in a worker thread. */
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

/** Loads the module from a source of `createWeavon` in `core.mjs`. */
export async function loadModule(source) {
  const core = await createWeavon(source);
  return workerThreads ? new NodeWasm(core) : core;
}

let defaultCore = null;

/** Returns the addon, or the module that is next to the package. */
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

/** Reads the module at a path, by default the module that is next to the package. */
export function readWasm(path = defaultWasmPath()) {
  if (!fs) {
    throw invalid("only Node.js reads the module from a file. In a browser, use createWeavon(fetch(url)).");
  }
  try {
    return fs.readFileSync(path);
  } catch (error) {
    throw invalid(`could not read the module at ${String(path)}: ${error.message}`, { cause: error });
  }
}
