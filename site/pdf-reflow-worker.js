// The calls into companions/web-reflow. The page runs `host` for edits. It also
// puts both functions into a blob worker that reads one file or writes one export.
// A blob worker gets the policy of the page, so it has no network access.

/** Run the engine in one instance. The next call replaces the bytes of a result. */
export function host(instance) {
  const { memory, main, __indirect_function_table: table } = instance.exports;
  const call = table.get(main(0, 0));
  const decoder = new TextDecoder("utf-8", { fatal: true });
  const encoder = new TextEncoder();
  function run(op, a = 0, b = 0) {
    const result = call(op, a, b);
    const bytes = new Uint8Array(memory.buffer, Number(result >> 32n), Number(result & 0x7fffffffn));
    if (result & 0x80000000n) throw new Error(decoder.decode(bytes));
    return bytes;
  }
  function write(bytes) {
    run(0, bytes.length).set(bytes);
  }
  return {
    run,
    write,
    type: (text) => write(encoder.encode(text)),
    json: (bytes) => JSON.parse(decoder.decode(bytes)),
  };
}

/** Collect the parts of one file, run one operation on it and reply once. */
export function work() {
  let engine, target, op, rest;
  self.onmessage = ({ data }) => {
    const reply = {};
    try {
      if (data.module) {
        ({ op, size: rest } = data);
        engine = host(new WebAssembly.Instance(data.module, {}));
        target = engine.run(0, rest);
      } else {
        target.set(data.part, target.length - rest);
        rest -= data.part.length;
      }
      if (rest) return;
      if (op !== 1) engine.run(2);
      reply.result = engine.run(op).slice();
    } catch (error) {
      const stopped = error instanceof WebAssembly.RuntimeError || error instanceof RangeError;
      reply.error = stopped ? "The local memory or work limit was reached. Try fewer pages." : error.message;
    }
    postMessage(reply, reply.result ? [reply.result.buffer] : []);
  };
}
