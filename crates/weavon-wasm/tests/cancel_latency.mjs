import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import { CancelToken, ResultCode, createWeavon } from "../js/weavon.mjs";
import { latencyInputs, nodeWorker } from "./backends.mjs";

const LIMIT_MS = 50;
const RUNS = 5;
const SHARES = [0.1, 0.3, 0.5, 0.7, 0.9];

const [, script, modulePath] = process.argv;
if (modulePath === undefined) {
  console.error(`Usage: node ${script} PATH_TO_WEAVON_WASM`);
  process.exit(2);
}
const bytes = await readFile(modulePath);
const weavon = await createWeavon(bytes);
const worker = await nodeWorker(bytes);
let slow = 0;

async function stopInThread(options, delay) {
  const stop = performance.now() + delay;
  const cancelToken = {
    get isCancelled() {
      return performance.now() >= stop;
    },
  };
  return latency(() => weavon.convertBytes({ ...options, cancelToken }), () => stop);
}

async function stopWorker(options, delay) {
  const cancelToken = new CancelToken();
  let stop;
  setTimeout(() => {
    stop = performance.now();
    cancelToken.cancel();
  }, delay);
  return latency(() => worker.convertBytesAsync({ ...options, cancelToken }), () => stop);
}

async function latency(run, stop) {
  try {
    await run();
    return null;
  } catch (error) {
    const end = performance.now();
    assert.equal(error.code, ResultCode.CANCELLED, error.message);
    return end - stop();
  }
}

for (const [name, options] of latencyInputs(weavon)) {
  weavon.convertBytes(options);
  const start = performance.now();
  weavon.convertBytes(options);
  const full = performance.now() - start;
  for (const [kind, measure] of [["thread", stopInThread], ["worker", stopWorker]]) {
    const latencies = [];
    for (let run = 0; run < RUNS; run += 1) {
      for (const share of SHARES) {
        latencies.push(await measure(options, full * share));
      }
    }
    const stopped = latencies.filter((value) => value !== null).sort((a, b) => a - b);
    const most = stopped.at(-1) ?? 0;
    slow += kind === "worker" && most >= LIMIT_MS ? 1 : 0;
    const time = (value) => value?.toFixed(1) ?? "-";
    console.log(
      `${name} (${full.toFixed(0)} ms), ${kind}: ${stopped.length} of ${latencies.length} runs stopped, ` +
        `median ${time(stopped[stopped.length >> 1])} ms, range ${time(stopped[0])} to ${time(stopped.at(-1))} ms`,
    );
  }
}
await worker.close();
process.exit(slow === 0 ? 0 : 1);
