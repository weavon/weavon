import { Worker } from "node:worker_threads";

import { createWeavonWorker } from "../js/weavon.mjs";

/** Returns a `WeavonWorker` that uses the worker threads of Node.js. */
export function nodeWorker(source) {
  const script = `
    import { parentPort } from "node:worker_threads";
    import { serveWorker } from ${JSON.stringify(new URL("../js/weavon.mjs", import.meta.url).href)};
    serveWorker(parentPort);`;
  const url = new URL(`data:text/javascript,${encodeURIComponent(script)}`);
  return createWeavonWorker(source, { spawn: () => new Worker(url) });
}

/** Returns the conversions of the latency tests as `[name, options]`. */
export function latencyInputs(core) {
  const { features } = core.version();
  const has = (feature) => features.includes(feature) || features.includes("all-formats");
  const part = (n) =>
    `## Part ${n}\n\nSome *text* with \`code\`, [a link](#p${n}) and **more** text for part ${n}.\n\n` +
    `${n % 20 === 0 ? `| a | b |\n|---|---|\n| ${n} | two |\n\n` : ""}- one\n- two\n\n\`\`\` rust\nfn part_${n}() {}\n\`\`\`\n\n`;
  const markdown = (parts) => Array.from({ length: parts }, (_, n) => part(n)).join("");
  const large = markdown(25_000);
  const inputs = [
    ["markdown to html", { input: large, from: "markdown", to: "html" }],
    ["markdown to json", { input: large, from: "markdown", to: "json" }],
    ["html to markdown", { input: core.convert({ input: large, to: "html" }), from: "html", to: "markdown" }],
  ];
  if (has("office")) {
    const docx = core.convertBytes({ input: markdown(1_000), from: "markdown", to: "docx" });
    inputs.push(
      ["markdown to docx", { input: markdown(1_000), from: "markdown", to: "docx" }],
      ["docx to markdown", { input: docx, from: "docx", to: "markdown" }],
    );
  }
  if (has("latex")) {
    inputs.push(["markdown to latex", { input: large, from: "markdown", to: "latex", standalone: true }]);
  }
  if (has("epub")) {
    inputs.push(["markdown to epub", { input: markdown(1_000), from: "markdown", to: "epub" }]);
  }
  if (has("pdf")) {
    const pdf = core.convertBytes({ input: markdown(1_000), from: "markdown", to: "pdf" });
    inputs.push(
      ["markdown to pdf", { input: markdown(1_000), from: "markdown", to: "pdf" }],
      ["pdf to markdown", { input: pdf, from: "pdf", to: "markdown" }],
    );
  }
  return inputs;
}
