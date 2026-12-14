import { existsSync, readFileSync } from "node:fs";
import path from "node:path";
import { expect, it } from "vitest";

const dist = path.resolve(__dirname, "../dist-web");
const index = path.join(dist, "index.html");
const DATA_URL = /data:[a-z]+\/[a-z0-9.+-]+[;,]/i;

it.skipIf(!existsSync(index))(
  "built_page_has_no_inline_code_or_data_urls",
  () => {
    const html = readFileSync(index, "utf8");
    const scripts = [...html.matchAll(/<script\b([^>]*)>/g)].map((m) => m[1]);
    expect(scripts.length).toBeGreaterThan(0);
    for (const attrs of scripts) expect(attrs).toMatch(/\bsrc=/);
    expect(html).not.toMatch(/<style\b/);
    expect(html).not.toMatch(/\bstyle=/);
    expect(html).not.toMatch(DATA_URL);
    const refs = [...html.matchAll(/(?:src|href)="([^"]+)"/g)].map((m) => m[1]);
    expect(refs.length).toBeGreaterThan(1);
    for (const ref of refs) {
      expect(existsSync(path.join(dist, ref))).toBe(true);
    }
    for (const file of refs.filter(
      (r) => r.endsWith(".js") || r.endsWith(".css"),
    )) {
      expect(readFileSync(path.join(dist, file), "utf8")).not.toMatch(DATA_URL);
    }
  },
);
