import { parentPort } from "node:worker_threads";

import { serveWorker } from "../core.mjs";

serveWorker(parentPort);
