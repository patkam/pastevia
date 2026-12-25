import { readFileSync } from "node:fs";
import { createServer } from "node:http";

const PORT = 4180;

export function serveUpdate(announcement, installer) {
  const genuine = readFileSync(installer);
  const altered = Buffer.from(genuine);
  altered[altered.length - 1] ^= 1;
  let served = altered;
  const server = createServer(({ url }, response) => {
    const body = url === "/latest.json" ? readFileSync(announcement) : served;
    response.setHeader("content-length", body.length);
    response.end(body);
  });
  server.listen(PORT, "127.0.0.1");
  return () => {
    served = genuine;
  };
}
