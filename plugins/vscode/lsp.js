"use strict";

const { spawn } = require("node:child_process");

const HEADER_DELIMITER = Buffer.from("\r\n\r\n", "ascii");

function encodeMessage(message) {
  const body = Buffer.from(JSON.stringify(message), "utf8");
  const header = Buffer.from(`Content-Length: ${body.length}\r\n\r\n`, "ascii");
  return Buffer.concat([header, body]);
}

class MessageParser {
  constructor() {
    this.buffer = Buffer.alloc(0);
  }

  feed(chunk) {
    this.buffer = this.buffer.length === 0 ? Buffer.from(chunk) : Buffer.concat([this.buffer, chunk]);
    const messages = [];
    while (true) {
      const boundary = this.buffer.indexOf(HEADER_DELIMITER);
      if (boundary === -1) break;
      const headerText = this.buffer.subarray(0, boundary).toString("ascii");
      const length = parseContentLength(headerText);
      const bodyStart = boundary + HEADER_DELIMITER.length;
      if (length === null) {
        this.buffer = this.buffer.subarray(bodyStart);
        continue;
      }
      if (this.buffer.length < bodyStart + length) break;
      const bodyText = this.buffer.subarray(bodyStart, bodyStart + length).toString("utf8");
      this.buffer = this.buffer.subarray(bodyStart + length);
      messages.push(JSON.parse(bodyText));
    }
    return messages;
  }
}

function parseContentLength(headerText) {
  for (const line of headerText.split("\r\n")) {
    const colon = line.indexOf(":");
    if (colon === -1) continue;
    if (line.slice(0, colon).trim().toLowerCase() === "content-length") {
      const value = Number.parseInt(line.slice(colon + 1).trim(), 10);
      return Number.isFinite(value) && value >= 0 ? value : null;
    }
  }
  return null;
}

class LspClient {
  constructor({
    command = "weavon",
    args = ["lsp", "--stdio"],
    cwd,
    rootUri = null,
    onNotification = () => {},
    onError = () => {},
    onExit = () => {},
    spawnFn = spawn,
  } = {}) {
    this.command = command;
    this.args = args;
    this.cwd = cwd;
    this.rootUri = rootUri;
    this.onNotification = onNotification;
    this.onError = onError;
    this.onExit = onExit;
    this.spawnFn = spawnFn;
    this.state = "stopped";
    this.child = null;
    this.parser = new MessageParser();
    this.nextId = 1;
    this.pending = new Map();
    this.capabilities = null;
    this.startPromise = null;
  }

  start() {
    if (this.state === "running") return Promise.resolve(this.capabilities);
    if (this.state === "starting" && this.startPromise) return this.startPromise;
    this.state = "starting";
    this.parser = new MessageParser();
    this.startPromise = this._spawnAndInitialize().catch((error) => {
      this._cleanupProcess(error);
      throw error;
    });
    return this.startPromise;
  }

  async _spawnAndInitialize() {
    const child = this.spawnFn(this.command, this.args, {
      cwd: this.cwd,
      stdio: ["pipe", "pipe", "pipe"],
      windowsHide: true,
    });
    this.child = child;
    child.stdin?.on("error", () => {});
    child.stdout.on("data", (chunk) => this._handleStdout(chunk));
    child.stderr?.on("data", () => {});
    child.on("error", (error) => {
      const wrapped =
        error.code === "ENOENT"
          ? new Error(`Weavon could not start ${this.command}. Install weavon or set weavon.binaryPath.`)
          : error;
      this._cleanupProcess(wrapped);
      this.onError(wrapped);
    });
    child.on("exit", (code, signal) => {
      if (this.child !== child) return;
      const wasStopping = this.state === "stopping";
      this._cleanupProcess(new Error(`weavon lsp exited (${signal ?? code ?? "unknown"}).`));
      if (!wasStopping) this.onExit({ code, signal });
    });

    const result = await this._sendRequest("initialize", {
      processId: process.pid,
      rootUri: this.rootUri,
      capabilities: {
        textDocument: {
          publishDiagnostics: {},
          hover: { contentFormat: ["markdown", "plaintext"] },
          completion: { completionItem: { snippetSupport: false } },
          documentSymbol: { hierarchicalDocumentSymbolSupport: true },
          definition: {},
          references: {},
        },
      },
    });
    if (this.child !== child || this.state !== "starting") {
      throw new Error("weavon lsp stopped during initialization.");
    }
    this.capabilities = result?.capabilities ?? {};
    this.state = "running";
    this.notify("initialized", {});
    return this.capabilities;
  }

  _handleStdout(chunk) {
    let messages;
    try {
      messages = this.parser.feed(chunk);
    } catch (error) {
      this.onError(error);
      return;
    }
    for (const message of messages) {
      if (message.id !== undefined && message.method !== undefined) {
        this._write({ jsonrpc: "2.0", id: message.id, result: null });
      } else if (message.id !== undefined) {
        const entry = this.pending.get(message.id);
        if (!entry) continue;
        this.pending.delete(message.id);
        clearTimeout(entry.timer);
        if (message.error) entry.reject(new Error(message.error.message || "LSP request failed."));
        else entry.resolve(message.result);
      } else if (message.method !== undefined) {
        this.onNotification(message.method, message.params);
      }
    }
  }

  _write(message) {
    if (!this.child?.stdin || this.child.stdin.destroyed || !this.child.stdin.writable) return false;
    this.child.stdin.write(encodeMessage(message));
    return true;
  }

  _sendRequest(method, params, timeoutMs = 15000) {
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        if (!this.pending.delete(id)) return;
        reject(new Error(`weavon lsp timed out on ${method}.`));
      }, timeoutMs);
      timer.unref?.();
      this.pending.set(id, { resolve, reject, timer });
      if (!this._write({ jsonrpc: "2.0", id, method, params })) {
        this.pending.delete(id);
        clearTimeout(timer);
        reject(new Error(`weavon lsp is not writable for ${method}.`));
      }
    });
  }

  request(method, params, { timeoutMs = 15000 } = {}) {
    if (this.state !== "running") return Promise.reject(new Error("weavon lsp is not running."));
    return this._sendRequest(method, params, timeoutMs);
  }

  notify(method, params) {
    if (this.state !== "running" && this.state !== "stopping") return false;
    return this._write({ jsonrpc: "2.0", method, params });
  }

  didOpen({ uri, languageId, version, text }) {
    return this.notify("textDocument/didOpen", {
      textDocument: { uri, languageId, version, text },
    });
  }

  didChange({ uri, version, text }) {
    return this.notify("textDocument/didChange", {
      textDocument: { uri, version },
      contentChanges: [{ text }],
    });
  }

  didSave({ uri }) {
    return this.notify("textDocument/didSave", { textDocument: { uri } });
  }

  didClose({ uri }) {
    return this.notify("textDocument/didClose", { textDocument: { uri } });
  }

  hover(uri, position) {
    return this.request("textDocument/hover", { textDocument: { uri }, position });
  }

  completion(uri, position, context) {
    const params = { textDocument: { uri }, position };
    if (context) params.context = context;
    return this.request("textDocument/completion", params);
  }

  definition(uri, position) {
    return this.request("textDocument/definition", { textDocument: { uri }, position });
  }

  references(uri, position, includeDeclaration = true) {
    return this.request("textDocument/references", {
      textDocument: { uri },
      position,
      context: { includeDeclaration },
    });
  }

  documentSymbols(uri) {
    return this.request("textDocument/documentSymbol", { textDocument: { uri } });
  }

  async stop() {
    if (this.state === "stopped") return;
    const child = this.child;
    const wasRunning = this.state === "running";
    this.state = "stopping";
    for (const [id, entry] of this.pending.entries()) {
      this.pending.delete(id);
      clearTimeout(entry.timer);
      entry.reject(new Error("weavon lsp stopped."));
    }
    if (wasRunning && child && !child.killed) {
      try {
        await this._sendRequest("shutdown", null, 1500);
      } catch {}
      this._write({ jsonrpc: "2.0", method: "exit", params: null });
    }
    this._cleanupProcess(new Error("weavon lsp stopped."));
    if (child && child.exitCode === null && !child.killed) {
      child.kill();
    }
  }

  _cleanupProcess(error) {
    for (const [id, entry] of this.pending.entries()) {
      this.pending.delete(id);
      clearTimeout(entry.timer);
      entry.reject(error);
    }
    const child = this.child;
    this.child = null;
    this.capabilities = null;
    this.startPromise = null;
    this.state = "stopped";
    if (child?.stdin && !child.stdin.destroyed) {
      try {
        child.stdin.end();
      } catch {}
    }
  }
}

module.exports = {
  encodeMessage,
  MessageParser,
  LspClient,
};
