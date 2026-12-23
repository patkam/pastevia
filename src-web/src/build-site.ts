import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import path from "node:path";
import { build, createServer, type Manifest } from "vite";
import type { Release } from "./releases.ts";
import { LANGS, outFile, PATHS, searchFile } from "./site.ts";

const root = path.resolve(import.meta.dirname, "..");

export async function buildSite(outDir: string, releases: Release[]) {
  await build({ root, logLevel: "warn", build: { outDir } });
  const manifestFile = path.join(outDir, "manifest.json");
  const manifest: Manifest = JSON.parse(readFileSync(manifestFile, "utf8"));
  rmSync(manifestFile);
  const files = Object.values(manifest).map(({ file }) => `/${file}`);
  const assets = {
    css: files.filter((file) => file.endsWith(".css")),
    js: files.filter((file) => file.endsWith(".js")),
    csp: true,
  };

  const write = (file: string, content: string) => {
    const target = path.join(outDir, file);
    mkdirSync(path.dirname(target), { recursive: true });
    writeFileSync(target, content);
  };
  const server = await createServer({
    root,
    logLevel: "warn",
    server: { middlewareMode: true, hmr: false, ws: false },
  });
  try {
    const view = (await server.ssrLoadModule(
      "/src/view.tsx",
    )) as typeof import("./view.tsx");
    const content = (await server.ssrLoadModule(
      "/src/content.ts",
    )) as typeof import("./content.ts");
    for (const lang of LANGS) {
      for (const page of PATHS) {
        write(outFile(lang, page), view.render(lang, page, releases, assets));
      }
      write(searchFile(lang), JSON.stringify(content.searchIndex(lang)));
    }
    write("404.html", view.renderNotFound(assets));
  } finally {
    await server.close();
  }
}
