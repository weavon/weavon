const BINARY_FORMATS = new Set(["pdf", "docx", "odt", "ods", "epub", "epub2", "epub3", "pptx", "xlsx"]);

const strictDecoder = new TextDecoder("utf-8", { fatal: true });

export function toBuffer(bytes) {
  if (typeof globalThis.Buffer !== "function") {
    return bytes;
  }
  return globalThis.Buffer.from(bytes.buffer, bytes.byteOffset, bytes.byteLength);
}

export function textOrBuffer(bytes, to) {
  const [name] = String(to).toLowerCase().split(/[+-]/, 1);
  if (BINARY_FORMATS.has(name)) {
    return toBuffer(bytes);
  }
  try {
    return strictDecoder.decode(bytes);
  } catch {
    return toBuffer(bytes);
  }
}
