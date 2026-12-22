const BINARY_FORMATS = new Set(["pdf", "docx", "odt", "ods", "epub", "epub2", "epub3", "pptx", "xlsx"]);

const strictDecoder = new TextDecoder("utf-8", { fatal: true });

/** Returns bytes as a `Buffer`, or without a change where there is no `Buffer`. */
export function toBuffer(bytes) {
  if (typeof globalThis.Buffer !== "function") {
    return bytes;
  }
  return globalThis.Buffer.from(bytes.buffer, bytes.byteOffset, bytes.byteLength);
}

/** Returns the output in the format `to` as a string, or as a `Buffer` for a binary format. */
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
