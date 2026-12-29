"use strict";

function editorFrame(data) {
  if (!(data instanceof Uint8Array) || data.byteLength < 12 || data.byteLength > 32 * 1024 * 1024) {
    throw new Error("Invalid editor frame size.");
  }
  const prefix = new DataView(data.buffer, data.byteOffset, 12);
  const size = prefix.getUint32(0, true);
  const length = prefix.getBigUint64(4, true);
  if (!size || size > 4096 || 12 + size > data.byteLength || length !== BigInt(data.byteLength - 12 - size)) {
    throw new Error("Invalid editor frame lengths.");
  }
  const decoder = new TextDecoder("utf-8", { fatal: true });
  const header = JSON.parse(decoder.decode(data.subarray(12, 12 + size)));
  if (header?.protocol !== "editor.v1") throw new Error("Unsupported editor protocol.");
  return { header, body: data.subarray(12 + size) };
}

if (typeof module !== "undefined") module.exports = editorFrame;
