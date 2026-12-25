import { once } from "node:events";
import { readFileSync } from "node:fs";
import { createServer } from "node:http";
import {
  isMainThread,
  parentPort,
  Worker,
  workerData,
} from "node:worker_threads";

const PORT = 4180;

export async function serveUpdate(announcement, installer) {
  const worker = new Worker(new URL(import.meta.url), {
    workerData: { announcement, installer },
  });
  await once(worker, "message");
  return async () => {
    worker.postMessage("genuine");
    await once(worker, "message");
  };
}

if (!isMainThread) {
  const { announcement, installer } = workerData;
  const genuine = readFileSync(installer);
  const altered = Buffer.from(genuine);
  altered[altered.length - 1] ^= 1;
  let served = altered;
  const server = createServer(({ url }, response) => {
    const body = url === "/latest.json" ? readFileSync(announcement) : served;
    response.setHeader("content-length", body.length);
    response.end(body);
  });
  parentPort.on("message", () => {
    served = genuine;
    parentPort.postMessage("genuine");
  });
  server.listen(PORT, "127.0.0.1", () => parentPort.postMessage("listening"));
}
