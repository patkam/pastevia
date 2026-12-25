import {
  existsSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
} from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { afterAll, beforeAll, expect, it } from "vitest";
import { buildSite } from "./build-site.ts";
import type { Release } from "./releases.ts";
import { CSP, href, LANGS, outFile, PATHS, REPO } from "./site.ts";
import { TEXT } from "./text.ts";
import { render, renderNotFound } from "./view.tsx";

const root = path.resolve(import.meta.dirname, "../..");
const dist = mkdtempSync(path.join(tmpdir(), "pastevia-site-"));
const read = (file: string) => readFileSync(path.join(dist, file), "utf8");
const parse = (html: string) =>
  new DOMParser().parseFromString(html, "text/html");
const pages = LANGS.flatMap((lang) =>
  PATHS.map((page) => ({
    lang,
    url: href(lang, page),
    file: outFile(lang, page),
  })),
);

const RELEASE: Release = {
  version: "1.0.0",
  date: "2027-01-02",
  prerelease: true,
  url: `${REPO}/releases/tag/v1.0.0`,
  notes: "## New\n\n<script>alert(1)</script>",
  assets: [
    {
      name: "Pastevia_1.0.0_x64-setup.exe",
      size: 3926602,
      sha256: "ab".repeat(32),
      url: `${REPO}/releases/download/v1.0.0/Pastevia_1.0.0_x64-setup.exe`,
      os: "windows",
    },
  ],
};

const show = (page: "/" | "/download/" | "/changelog/", releases: Release[]) =>
  parse(render("en", page, releases, { css: [], js: [], csp: true }));

beforeAll(() => buildSite(dist, []), 60_000);
afterAll(() => rmSync(dist, { recursive: true }));

it("every_page_exists_with_its_language_title_and_one_main_heading", () => {
  const titles = new Set<string>();
  for (const { lang, file } of pages) {
    const doc = parse(read(file));
    expect(doc.documentElement.lang).toBe(lang);
    expect(doc.querySelectorAll("h1"), file).toHaveLength(1);
    expect(doc.querySelector('meta[name="description"]')).not.toBeNull();
    titles.add(`${lang} ${doc.title}`);
  }
  expect(titles.size).toBe(pages.length);
});

it("built_files_are_exactly_the_rendered_pages", () => {
  const files = readdirSync(path.join(dist, "assets"));
  const assets = {
    css: files.filter((f) => f.endsWith(".css")).map((f) => `/assets/${f}`),
    js: files.filter((f) => f.endsWith(".js")).map((f) => `/assets/${f}`),
    csp: true,
  };
  for (const lang of LANGS) {
    for (const page of PATHS) {
      expect(read(outFile(lang, page))).toBe(render(lang, page, [], assets));
    }
  }
  expect(read("404.html")).toBe(renderNotFound(assets));
});

it("every_link_and_anchor_works", () => {
  const ids = new Map(
    pages.map(({ url, file }) => [
      url,
      new Set([...parse(read(file)).querySelectorAll("[id]")].map((e) => e.id)),
    ]),
  );
  for (const file of [...pages.map((p) => p.file), "404.html"]) {
    const page = pages.find((p) => p.file === file)?.url ?? "/";
    for (const a of parse(read(file)).querySelectorAll("a")) {
      const url = new URL(a.getAttribute("href") ?? "", `https://site${page}`);
      const where = `${file}: ${url}`;
      if (url.origin === "https://site") {
        const target = ids.get(url.pathname);
        expect(target, where).toBeDefined();
        if (url.hash && file !== "404.html") {
          const id = decodeURIComponent(url.hash.slice(1));
          expect(target?.has(id), where).toBe(true);
        }
      } else {
        expect(url.protocol).toBe("https:");
        const inRepo = url.href.split(`${REPO}/blob/main/`)[1];
        if (inRepo)
          expect(existsSync(path.join(root, inRepo)), where).toBe(true);
      }
    }
  }
});

it("search_results_point_to_real_sections", () => {
  for (const lang of LANGS) {
    for (const { url } of JSON.parse(read(`search-${lang}.json`))) {
      const { pathname, hash } = new URL(url, "https://site");
      const doc = parse(read(`${pathname.slice(1)}index.html`));
      const id = decodeURIComponent(hash.slice(1));
      expect(hash === "" || doc.getElementById(id) !== null, url).toBe(true);
    }
  }
});

it("pages_load_nothing_from_other_sites_and_have_no_inline_code", () => {
  for (const { file } of [...pages, { file: "404.html" }]) {
    const doc = parse(read(file));
    const policy = doc.querySelector(
      'meta[http-equiv="Content-Security-Policy"]',
    );
    expect(policy?.getAttribute("content")).toBe(CSP);
    expect(doc.querySelectorAll("style, [style], iframe, img")).toHaveLength(0);
    for (const script of doc.querySelectorAll("script")) {
      expect(script.textContent).toBe("");
    }
    const loaded = [...doc.querySelectorAll("script, link")].map(
      (e) => e.getAttribute("src") ?? e.getAttribute("href") ?? "",
    );
    expect(loaded.length).toBeGreaterThan(2);
    for (const url of loaded) {
      expect(existsSync(path.join(dist, url)), url).toBe(true);
    }
    for (const element of doc.querySelectorAll("*")) {
      for (const name of element.getAttributeNames()) {
        expect(name).not.toMatch(/^on/);
      }
    }
  }
  for (const file of readdirSync(path.join(dist, "assets"))) {
    if (!/\.(css|js)$/.test(file)) continue;
    const code = read(`assets/${file}`);
    expect(code).not.toMatch(/url\(["']?(https?:|\/\/|data:)/);
    expect(code).not.toMatch(/cookie|localStorage|sendBeacon|@import/);
  }
});

it("vercel_sends_the_same_policy_and_forbids_framing", () => {
  const config = JSON.parse(
    readFileSync(path.join(root, "vercel.json"), "utf8"),
  );
  const headers = config.headers[0].headers;
  expect(config.headers[0].source).toBe("/(.*)");
  expect(headers[0]).toEqual({
    key: "Content-Security-Policy",
    value: `${CSP}; frame-ancestors 'none'`,
  });
});

it("dark_colours_match_the_app", () => {
  const dark = (css: string, selector: string) => {
    const body = css.split(selector)[1].split("}")[0];
    return [...body.matchAll(/(--[a-z-]+|color-scheme): ([^;]+);/g)].map((m) =>
      m.slice(1),
    );
  };
  const css = (file: string) => readFileSync(path.join(root, file), "utf8");
  const app = dark(css("src-app/tokens.css"), ".dark {");
  expect(app.length).toBeGreaterThan(10);
  expect(dark(css("src-web/src/site.css"), ":root {")).toEqual(app);
});

it("nothing_is_offered_for_download_before_a_release", () => {
  const doc = show("/download/", []);
  expect(doc.querySelectorAll("[data-os]")).toHaveLength(5);
  expect(doc.querySelectorAll('[data-slot="button"]')).toHaveLength(0);
  expect(
    show("/", []).querySelectorAll(
      '[data-slot="button"][href="/en/download/"]',
    ),
  ).toHaveLength(0);
  expect(show("/changelog/", []).body.textContent).toContain(
    TEXT.en.noReleases,
  );
});

it("released_file_is_listed_with_its_size_checksum_and_link", () => {
  const older = { ...RELEASE, version: "0.9.0", assets: [] };
  const doc = show("/download/", [older, RELEASE]);
  const [button, ...others] = doc.querySelectorAll('[data-slot="button"]');
  expect(others).toHaveLength(0);
  expect(button.getAttribute("href")).toBe(RELEASE.assets[0].url);
  const row = button.closest("[data-os]");
  expect(row?.getAttribute("data-os")).toBe("windows");
  expect(row?.textContent).toContain("1.0.0 (Beta)");
  expect(row?.textContent).toContain("3.7 MiB");
  expect(row?.textContent).toContain("ab".repeat(32));
  expect(
    show("/", [RELEASE])
      .querySelector('[data-slot="button"]')
      ?.getAttribute("href"),
  ).toBe("/en/download/");
});

it("changelog_shows_notes_date_and_link_without_running_html", () => {
  const stable = { ...RELEASE, version: "1.1.0", prerelease: false };
  const thai = { css: [], js: [], csp: false };
  const inThai = parse(render("th", "/download/", [RELEASE], thai));
  expect(inThai.querySelector('[data-slot="button"]')?.textContent).toMatch(
    /^ดาวน์โหลด /,
  );
  const doc = show("/changelog/", [stable, RELEASE]);
  expect(doc.querySelectorAll("article")).toHaveLength(2);
  const article = doc.querySelector("article");
  expect(article?.querySelector("time")?.textContent).toBe("2 January 2027");
  expect(article?.querySelector("a")?.getAttribute("href")).toBe(RELEASE.url);
  expect(article?.querySelector("script")).toBeNull();
  expect(article?.textContent).toContain("<script>alert(1)</script>");
});

it("small_screens_get_a_menu_with_the_same_pages", () => {
  const doc = show("/", []);
  const [wide, small] = doc.querySelectorAll(`nav[aria-label="Main"]`);
  const links = (nav: Element) =>
    [...nav.querySelectorAll("a")].map((a) => a.getAttribute("href"));
  expect(links(wide)).toHaveLength(4);
  expect(links(small)).toEqual([...links(wide), REPO]);
  const summary = small.closest("details")?.querySelector("summary");
  expect(summary?.getAttribute("aria-label")).toBe(TEXT.en.menu);
});
