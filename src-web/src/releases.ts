import { REPO } from "./site.ts";

export type Os = "windows" | "macos" | "linux" | "android" | "ios";
export type Asset = {
  name: string;
  size: number;
  sha256: string;
  url: string;
  os: Os;
};
export type Release = {
  version: string;
  date: string;
  prerelease: boolean;
  url: string;
  notes: string;
  assets: Asset[];
};

const API =
  "https://api.github.com/repos/patkam/pastevia/releases?per_page=100";
const SUMS = "SHA256SUMS.txt";
const EXTENSIONS: [string, Os][] = [
  [".exe", "windows"],
  [".dmg", "macos"],
  [".AppImage", "linux"],
  [".deb", "linux"],
  [".apk", "android"],
];

export class ChecksumMismatch extends Error {}

type Fetch = (url: string, init?: RequestInit) => Promise<Response>;
type Raw = Record<string, unknown>;

function text(raw: Raw, key: string): string {
  const value = raw[key];
  if (typeof value !== "string") throw new Error(`release has no ${key}`);
  return value;
}

function list(value: unknown): Raw[] {
  if (!Array.isArray(value)) throw new Error("releases are not a list");
  return value;
}

function repoUrl(raw: Raw, key: string): string {
  const url = text(raw, key);
  if (!url.startsWith(`${REPO}/releases/`)) {
    throw new Error(`${key} is outside the repository`);
  }
  return url;
}

function parseAsset(raw: Raw): Asset[] {
  const name = text(raw, "name");
  const os = EXTENSIONS.find(([end]) => name.endsWith(end))?.[1];
  if (!os) return [];
  const sha256 = text(raw, "digest").match(/^sha256:([0-9a-f]{64})$/)?.[1];
  if (!sha256) throw new Error(`${name} has no SHA-256`);
  if (typeof raw.size !== "number") throw new Error(`${name} has no size`);
  const url = repoUrl(raw, "browser_download_url");
  return [{ name, size: raw.size, sha256, url, os }];
}

async function get(fetch: Fetch, url: string): Promise<Response> {
  const response = await fetch(url, { signal: AbortSignal.timeout(10_000) });
  if (!response.ok) throw new Error(`${url} answered ${response.status}`);
  return response;
}

async function checkSums(fetch: Fetch, raw: Raw, assets: Asset[]) {
  const file = list(raw.assets).find((a) => a.name === SUMS);
  if (!file) throw new ChecksumMismatch(`${raw.tag_name} has no ${SUMS}`);
  const body = await (
    await get(fetch, repoUrl(file, "browser_download_url"))
  ).text();
  const sums = new Map(
    body
      .trim()
      .split("\n")
      .map((line) => line.trim().split(/\s+\*?/))
      .map(([sum, name]) => [name, sum]),
  );
  for (const { name, sha256 } of assets) {
    if (sums.get(name) !== sha256) {
      throw new ChecksumMismatch(`${name} does not match ${SUMS}`);
    }
  }
}

export async function fetchReleases(fetch: Fetch): Promise<Release[]> {
  const published = list(await (await get(fetch, API)).json()).filter(
    (raw) => raw.draft === false,
  );
  const releases = await Promise.all(
    published.map(async (raw) => {
      const assets = list(raw.assets).flatMap(parseAsset);
      const version = text(raw, "tag_name").replace(/^v/, "");
      if (assets.length > 0) await checkSums(fetch, raw, assets);
      return {
        version,
        date: text(raw, "published_at").slice(0, 10),
        prerelease: raw.prerelease === true || version.includes("-"),
        url: repoUrl(raw, "html_url"),
        notes: typeof raw.body === "string" ? raw.body : "",
        assets,
      };
    }),
  );
  return releases.sort((a, b) => b.date.localeCompare(a.date));
}

export async function loadReleases(
  fetch: Fetch,
  snapshot: Release[],
  warn: (message: string) => void,
): Promise<Release[]> {
  try {
    return await fetchReleases(fetch);
  } catch (error) {
    if (error instanceof ChecksumMismatch) throw error;
    warn(`using releases.json: ${error}`);
    return snapshot;
  }
}
