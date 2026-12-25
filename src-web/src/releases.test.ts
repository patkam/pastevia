import { expect, it, vi } from "vitest";
import { ChecksumMismatch, fetchReleases, loadReleases } from "./releases.ts";

const REPO = "https://github.com/patkam/pastevia";
const SUM = "ab".repeat(32);
const FILE = "Pastevia_1.0.0_x64-setup.exe";

const asset = (name: string, extra = {}) => ({
  name,
  size: 3926602,
  digest: `sha256:${SUM}`,
  browser_download_url: `${REPO}/releases/download/v1.0.0/${name}`,
  ...extra,
});

const release = (extra = {}) => ({
  tag_name: "v1.0.0",
  draft: false,
  prerelease: false,
  published_at: "2027-01-02T03:04:05Z",
  html_url: `${REPO}/releases/tag/v1.0.0`,
  body: "## New",
  assets: [asset(FILE), asset("SHA256SUMS.txt")],
  ...extra,
});

const server = (releases: unknown, sums = `${SUM} *${FILE}\n`) =>
  vi.fn(async (url: string) =>
    url.startsWith("https://api.github.com/")
      ? Response.json(releases)
      : new Response(sums),
  );

it("published_release_keeps_version_size_checksum_and_link", async () => {
  expect(await fetchReleases(server([release()]))).toEqual([
    {
      version: "1.0.0",
      date: "2027-01-02",
      prerelease: false,
      url: `${REPO}/releases/tag/v1.0.0`,
      notes: "## New",
      assets: [
        {
          name: FILE,
          size: 3926602,
          sha256: SUM,
          url: `${REPO}/releases/download/v1.0.0/${FILE}`,
          os: "windows",
        },
      ],
    },
  ]);
});

it("drafts_are_left_out_and_newest_comes_first", async () => {
  const found = await fetchReleases(
    server([
      release({ tag_name: "v0.9.0", published_at: "2026-12-30T00:00:00Z" }),
      release({ tag_name: "v2.0.0", draft: true, published_at: null }),
      release({ prerelease: true, body: null, assets: [] }),
    ]),
  );
  expect(found.map((r) => r.version)).toEqual(["1.0.0", "0.9.0"]);
  expect(found[0]).toMatchObject({ prerelease: true, notes: "", assets: [] });
});

it("a_version_with_a_suffix_is_a_test_version", async () => {
  const [beta] = await fetchReleases(
    server([release({ tag_name: "v1.0.0-beta.1" })]),
  );
  expect(beta).toMatchObject({ version: "1.0.0-beta.1", prerelease: true });
});

it("checksum_that_differs_from_the_published_list_stops_the_build", async () => {
  const wrong = server([release()], `${"cd".repeat(32)}  ${FILE}\n`);
  await expect(loadReleases(wrong, [], vi.fn())).rejects.toThrow(
    ChecksumMismatch,
  );
  const missing = server([release({ assets: [asset(FILE)] })]);
  await expect(loadReleases(missing, [], vi.fn())).rejects.toThrow(
    ChecksumMismatch,
  );
});

it.each([
  ["no network", vi.fn().mockRejectedValue(new Error("offline"))],
  ["rate limit", vi.fn(async () => new Response("", { status: 403 }))],
  ["not a list", server({ message: "no" })],
  ["foreign link", server([release({ html_url: "https://evil.example/" })])],
  ["no tag", server([release({ tag_name: 1 })])],
  ["no digest", server([release({ assets: [asset(FILE, { digest: "x" })] })])],
  ["no size", server([release({ assets: [asset(FILE, { size: "1" })] })])],
])("snapshot_is_used_when_the_answer_is_unusable: %s", async (_, fetch) => {
  const snapshot = await fetchReleases(server([release()]));
  const warn = vi.fn();
  expect(await loadReleases(fetch, snapshot, warn)).toBe(snapshot);
  expect(warn).toHaveBeenCalledOnce();
});
