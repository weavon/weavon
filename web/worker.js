"use strict";

importScripts("frame.js", "weavon.local.js");

const ready = loadWeavon();
const encode = new TextEncoder();
const decode = new TextDecoder("utf-8", { fatal: true });

function edit(engine, bytes, request) {
  const result = engine.send("edit", {
    body: encode.encode(JSON.stringify({ protocol: "editor.v1", ...request })),
    parts: new Map([["input", bytes]]),
  });
  if (result.code) throw new Error(JSON.parse(decode.decode(result.data)).error);
  return result.data;
}

self.onmessage = async ({ data: { generation, file, source, from, offset, change } }) => {
  try {
    const engine = await ready;
    const result = change && edit(engine, file, { source, from, action: "apply", ...change });
    const frame = result && editorFrame(result);
    const bytes = frame ? frame.body : file;
    const view = edit(engine, bytes, { source, from, action: "open", offset });
    const { header } = editorFrame(view);
    if (frame && frame.header.receipt.result.digest !== header.revision) {
      throw new Error("The saved document does not match the edit receipt.");
    }
    const output = result || file;
    self.postMessage({ generation, output, view, changed: Boolean(result), pages: engine.memoryPages },
      [output.buffer, view.buffer]);
  } catch (error) {
    const reason = encode.encode(error.message);
    self.postMessage({ generation, file, reason }, [file.buffer, reason.buffer]);
  }
};
