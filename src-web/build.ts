import path from "node:path";
import snapshot from "./releases.json" with { type: "json" };
import { buildSite } from "./src/build-site.ts";
import { loadReleases, type Release } from "./src/releases.ts";

const releases = await loadReleases(fetch, snapshot as Release[], console.warn);
await buildSite(path.resolve(import.meta.dirname, "dist"), releases);
console.log(`built the site with ${releases.length} releases`);
