// Loads the engine and the samples of pdf-reflow.html. The policy of that page
// blocks its requests, so this worker makes them. It never gets a document.
const SAMPLES = ["agreement", "resume", "paper"];

async function load(path) {
  const response = await fetch(new URL(path, import.meta.url));
  if (!response.ok) throw new Error(`${path} returned HTTP ${response.status}`);
  return response;
}

try {
  postMessage({ engine: await WebAssembly.compileStreaming(load("./wasm/reflow.wasm")) });
  for (const sample of SAMPLES) {
    const bytes = await (await load(`./samples/${sample}.pdf`)).arrayBuffer();
    postMessage({ sample, bytes }, [bytes]);
  }
} catch (error) {
  postMessage({ error: error.message });
}
close();
