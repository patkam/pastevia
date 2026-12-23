import { writeFileSync } from "node:fs";
import { fetchReleases } from "./src/releases.ts";

const releases = await fetchReleases(fetch);
writeFileSync(
  new URL("releases.json", import.meta.url),
  `${JSON.stringify(releases, null, 2)}\n`,
);
console.log(`saved ${releases.length} releases`);
