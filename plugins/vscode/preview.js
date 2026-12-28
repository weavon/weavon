"use strict";

const { spawn } = require("node:child_process");
const path = require("node:path");

const PREVIEW_FORMATS = new Set(["html", "pdf", "slides"]);
const PREVIEW_TARGETS = new Set(["webview", "browser"]);
const PREVIEW_URL_RE = / at (http:\/\/127\.0\.0\.1:(\d+)\/)\r?$/;

function parsePreviewUrl(line) {
  if (typeof line !== "string") return null;
  const match = line.match(PREVIEW_URL_RE);
  if (!match) return null;
  return { url: match[1], port: Number.parseInt(match[2], 10) };
}

function escapeHtml(text) {
  return String(text)
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

function previewWebviewHtml(url, title = "Weavon Preview") {
  const parsed = new URL(url);
  const origin = parsed.origin;
  const safeTitle = escapeHtml(title);
  const safeUrl = escapeHtml(url);
  return (
    "<!DOCTYPE html>\n" +
    '<html lang="en">\n' +
    "<head>\n" +
    '  <meta charset="utf-8">\n' +
    `  <meta http-equiv="Content-Security-Policy" content="default-src 'none'; frame-src ${origin}; style-src 'unsafe-inline';">\n` +
    `  <title>${safeTitle}</title>\n` +
    "  <style>html,body,iframe{margin:0;padding:0;width:100%;height:100%;border:0;overflow:hidden;}</style>\n" +
    "</head>\n" +
    "<body>\n" +
    `  <iframe src="${safeUrl}" title="${safeTitle}"></iframe>\n` +
    "</body>\n" +
    "</html>\n"
  );
}

class PreviewManager {
  constructor({ spawnFn = spawn, startupTimeoutMs = 10000 } = {}) {
    this.spawnFn = spawnFn;
    this.startupTimeoutMs = startupTimeoutMs;
    this.sessions = new Map();
  }

  activeCount() {
    return this.sessions.size;
  }

  get(file) {
    return this.sessions.get(file);
  }

  async open({ file, format = "html", port = 0, openIn = "webview", program = "weavon", cwd, vscode }) {
    if (!file) throw new Error("Save the document before opening a live preview.");
    if (!PREVIEW_FORMATS.has(format)) {
      throw new Error(`${format} is not a preview format. Use html, pdf or slides.`);
    }
    if (!PREVIEW_TARGETS.has(openIn)) {
      throw new Error(`${openIn} is not a preview target. Use webview or browser.`);
    }

    this.stop(file);

    const args = ["preview", file, "--format", format, "--port", String(port)];
    if (openIn === "browser") args.push("--open");

    const child = this.spawnFn(program, args, {
      cwd: cwd || path.dirname(file),
      stdio: ["ignore", "pipe", "pipe"],
      windowsHide: true,
    });

    const session = { file, format, child, url: null, port: null, panel: null, stopping: false };
    this.sessions.set(file, session);

    let bound;
    try {
      bound = await this._waitForUrl(child, program);
    } catch (error) {
      if (this.sessions.get(file) === session) this.stop(file);
      throw error;
    }

    if (this.sessions.get(file) !== session) {
      if (child.exitCode === null && !child.killed) child.kill();
      throw new Error("Live preview was stopped while starting.");
    }

    session.url = bound.url;
    session.port = bound.port;

    child.on("exit", () => {
      if (this.sessions.get(file) !== session) return;
      this.sessions.delete(file);
      const panel = session.panel;
      session.panel = null;
      if (panel && !session.stopping) {
        try {
          panel.dispose();
        } catch {}
      }
    });

    if (openIn === "webview" && vscode?.window?.createWebviewPanel) {
      const title = `Weavon Preview: ${path.basename(file)}`;
      const panel = vscode.window.createWebviewPanel(
        "weavonPreview",
        title,
        vscode.ViewColumn?.Beside ?? 2,
        { enableScripts: true, retainContextWhenHidden: true },
      );
      panel.webview.html = previewWebviewHtml(bound.url, title);
      session.panel = panel;
      panel.onDidDispose(() => {
        if (this.sessions.get(file) === session) {
          session.panel = null;
          this.stop(file);
        }
      });
    } else if (vscode?.window?.showInformationMessage) {
      Promise.resolve(vscode.window.showInformationMessage(`Weavon preview at ${bound.url}`, "Stop Preview")).then(
        (choice) => {
          if (choice === "Stop Preview" && this.sessions.get(file) === session) this.stop(file);
        },
        () => {},
      );
    }

    return session;
  }

  _waitForUrl(child, program) {
    return new Promise((resolve, reject) => {
      let settled = false;
      let stderrBuf = "";
      let allStderr = "";

      const finish = (fn, value) => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        child.stderr?.off?.("data", onStderr);
        child.off?.("error", onError);
        child.off?.("exit", onExit);
        fn(value);
      };

      const timer = setTimeout(() => {
        finish(reject, new Error("Timed out waiting for weavon preview to start."));
      }, this.startupTimeoutMs);
      timer.unref?.();

      const onStderr = (chunk) => {
        const text = chunk.toString("utf8");
        allStderr += text;
        stderrBuf += text;
        let nl = stderrBuf.indexOf("\n");
        while (nl !== -1) {
          const line = stderrBuf.slice(0, nl);
          stderrBuf = stderrBuf.slice(nl + 1);
          const parsed = parsePreviewUrl(line);
          if (parsed) {
            finish(resolve, parsed);
            return;
          }
          nl = stderrBuf.indexOf("\n");
        }
      };

      const onError = (error) => {
        const wrapped =
          error.code === "ENOENT"
            ? new Error(`Weavon could not start ${program}. Install weavon or set weavon.binaryPath.`)
            : error;
        finish(reject, wrapped);
      };

      const onExit = (code, signal) => {
        const detail = allStderr.trim();
        finish(reject, new Error(detail || `weavon preview stopped (${signal ?? code ?? "unknown"}).`));
      };

      child.stderr?.on("data", onStderr);
      child.on("error", onError);
      child.on("exit", onExit);
    });
  }

  stop(file) {
    const session = this.sessions.get(file);
    if (!session) return false;
    session.stopping = true;
    this.sessions.delete(file);
    const panel = session.panel;
    session.panel = null;
    if (panel) {
      try {
        panel.dispose();
      } catch {}
    }
    if (session.child && session.child.exitCode === null && !session.child.killed) {
      session.child.kill();
    }
    return true;
  }

  stopAll() {
    for (const file of [...this.sessions.keys()]) {
      this.stop(file);
    }
  }
}

module.exports = {
  PREVIEW_FORMATS,
  PREVIEW_TARGETS,
  parsePreviewUrl,
  previewWebviewHtml,
  PreviewManager,
};
