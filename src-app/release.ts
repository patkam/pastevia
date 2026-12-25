const RELEASES =
  "https://api.github.com/repos/patkam/pastevia/releases?per_page=20";
const TIMEOUT_MS = 10_000;
const VERSION =
  /^(\d{1,6})\.(\d{1,6})\.(\d{1,6})(?:-([0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*))?$/;

type Version = { core: number[]; pre: string[] };

function parse(version: string): Version | null {
  const found = version.length <= 40 && VERSION.exec(version);
  if (!found) return null;
  const [, major, minor, patch, pre] = found;
  return {
    core: [Number(major), Number(minor), Number(patch)],
    pre: pre ? pre.split(".") : [],
  };
}

function comparePart(a: string, b: string): number {
  const [x, y] = [a, b].map((p) => (/^\d+$/.test(p) ? Number(p) : null));
  if (x !== null && y !== null) return x - y;
  if (x !== null) return -1;
  if (y !== null) return 1;
  return a === b ? 0 : a < b ? -1 : 1;
}

function compare(a: Version, b: Version): number {
  for (const [i, n] of a.core.entries()) {
    if (n !== b.core[i]) return n - b.core[i];
  }
  if (a.pre.length === 0 || b.pre.length === 0) {
    return b.pre.length - a.pre.length;
  }
  for (const [i, part] of a.pre.entries()) {
    if (i >= b.pre.length) return 1;
    const order = comparePart(part, b.pre[i]);
    if (order !== 0) return order;
  }
  return a.pre.length - b.pre.length;
}

type Raw = Record<string, unknown>;

const isRecord = (value: unknown): value is Raw =>
  typeof value === "object" && value !== null;

function hasApk(release: Raw): boolean {
  return (
    Array.isArray(release.assets) &&
    release.assets.some(
      (a) =>
        isRecord(a) && typeof a.name === "string" && a.name.endsWith(".apk"),
    )
  );
}

export function newerApk(releases: unknown, current: string): string | null {
  const own = parse(current);
  if (!own || !Array.isArray(releases)) return null;
  let best: { name: string; version: Version } | null = null;
  for (const release of releases) {
    if (!isRecord(release) || release.draft !== false || !hasApk(release)) {
      continue;
    }
    if (typeof release.tag_name !== "string") continue;
    const name = release.tag_name.replace(/^v/, "");
    const version = parse(name);
    if (!version) continue;
    if (own.pre.length === 0 && version.pre.length > 0) continue;
    if (compare(version, best?.version ?? own) > 0) best = { name, version };
  }
  return best?.name ?? null;
}

export async function findNewerApk(current: string): Promise<string | null> {
  const response = await fetch(RELEASES, {
    signal: AbortSignal.timeout(TIMEOUT_MS),
    credentials: "omit",
    referrerPolicy: "no-referrer",
  });
  if (!response.ok) throw new Error(`releases answered ${response.status}`);
  return newerApk(await response.json(), current);
}
