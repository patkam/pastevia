import androidConf from "../src-core/tauri.android.conf.json";
import conf from "../src-core/tauri.conf.json";
import { findNewerApk, newerApk } from "./release";

const release = (tag: string, extra: Record<string, unknown> = {}) => ({
  tag_name: tag,
  draft: false,
  assets: [{ name: `Pastevia_${tag.slice(1)}_arm64.apk` }],
  ...extra,
});

afterEach(() => vi.unstubAllGlobals());

it("orders versions the way semver does", () => {
  const ascending = [
    "1.0.0-alpha",
    "1.0.0-alpha.1",
    "1.0.0-beta",
    "1.0.0-beta.2",
    "1.0.0-beta.11",
    "1.0.0-beta.rc",
    "1.0.0",
    "1.0.1",
    "1.2.0",
    "1.10.0",
    "2.0.0",
  ];
  const older = "0.9.0-alpha";
  const all = ascending.map((v) => release(`v${v}`));
  for (const [i, version] of ascending.entries()) {
    const upTo = all.slice(0, i + 1);
    expect(newerApk(upTo, older)).toBe(version);
    expect(newerApk([...upTo].reverse(), older)).toBe(version);
    expect(newerApk(upTo, version)).toBeNull();
  }
});

it("does not offer a beta to someone on a stable version", () => {
  const beta = release("v1.1.0-beta.1");
  expect(newerApk([beta], "1.0.0")).toBeNull();
  expect(newerApk([beta, release("v1.0.1")], "1.0.0")).toBe("1.0.1");
  expect(newerApk([beta], "1.0.0-beta.1")).toBe("1.1.0-beta.1");
});

it("skips drafts and releases without an APK", () => {
  const skipped = [
    release("v2.0.0", { draft: true }),
    release("v2.0.0", { draft: undefined }),
    release("v2.0.0", { assets: [{ name: "Pastevia_x64-setup.exe" }] }),
    release("v2.0.0", { assets: [] }),
  ];
  expect(newerApk(skipped, "1.0.0")).toBeNull();
  expect(newerApk([...skipped, release("v1.1.0")], "1.0.0")).toBe("1.1.0");
});

it("ignores answers it does not understand", () => {
  const odd = [
    null,
    "v2.0.0",
    release("v2.0.0", { tag_name: 2 }),
    release("v2.0.0", { assets: "x.apk" }),
    release("v2.0.0", { assets: [null, { name: 1 }] }),
    release("nightly"),
    release("v2.0"),
    release("v2.0.0/../x"),
    release(`v2.0.0-${"a".repeat(40)}`),
  ];
  expect(newerApk(odd, "1.0.0")).toBeNull();
  for (const bad of [null, {}, { message: "rate limited" }, "[]"]) {
    expect(newerApk(bad, "1.0.0")).toBeNull();
  }
  expect(newerApk([release("v2.0.0")], "dev")).toBeNull();
});

it("asks GitHub without credentials or a referrer", async () => {
  const fetch = vi.fn(async (_url: string, _init: RequestInit) =>
    Response.json([release("v1.0.1")]),
  );
  vi.stubGlobal("fetch", fetch);
  await expect(findNewerApk("1.0.0")).resolves.toBe("1.0.1");
  const [url, init] = fetch.mock.calls[0];
  expect(new URL(url).origin).toBe("https://api.github.com");
  expect(init).toMatchObject({
    credentials: "omit",
    referrerPolicy: "no-referrer",
  });
});

it("fails when GitHub refuses", async () => {
  vi.stubGlobal("fetch", async () => new Response("{}", { status: 403 }));
  await expect(findNewerApk("1.0.0")).rejects.toThrow("403");
});

it("lets the Android page reach GitHub's API and nothing else new", () => {
  const own = conf.app.security.csp;
  expect(own).not.toContain("connect-src");
  expect(androidConf.app.security.csp).toBe(
    `${own}; connect-src 'self' ipc: http://ipc.localhost https://api.github.com`,
  );
});
