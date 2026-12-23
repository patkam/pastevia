// @vitest-environment node
import { readFileSync } from "node:fs";
import path from "node:path";
import { expect, it } from "vitest";
import { doc, page, searchIndex, VERSION } from "./content.ts";
import { sections } from "./markdown.ts";
import { DOCS, LANGS, type Lang } from "./site.ts";
import { TEXT } from "./text.ts";

const root = path.resolve(import.meta.dirname, "../..");
const read = (file: string) =>
  readFileSync(path.join(root, file), "utf8").replaceAll("\r\n", "\n");
const blocks = (text: string) =>
  [...text.matchAll(/```\w*\n([\s\S]*?)```/g)].map((m) => m[1].trim());
const flags = (text: string) =>
  [...text.matchAll(/^\| `(-[a-z-]+)`/gm)].map((m) => m[1]);
const number = (file: string, name: string) => {
  const value = read(file).match(
    new RegExp(`const ${name}: \\w+ = ([\\d* ]+);`),
  )?.[1];
  if (!value) throw new Error(`${name} not found in ${file}`);
  return value.split("*").reduce((total, part) => total * Number(part), 1);
};
const all = (lang: Lang) =>
  [
    ...DOCS.map((name) => doc(lang, name).body),
    ...["faq", "security", "open-source"].map((name) => page(lang, name).body),
  ].join("\n");

const KIB = 1024;
const MIB = 1024 * KIB;

it("english_relay_guide_has_the_same_commands_and_options", () => {
  const readme = read("relay/README.md");
  const english = doc("en", "self-host-relay").body;
  expect(blocks(readme).length).toBeGreaterThan(5);
  expect(blocks(english)).toEqual(blocks(readme));
  expect(flags(english)).toEqual(flags(readme));
  expect(doc("th", "self-host-relay").body).not.toMatch(/PV-\d/);
});

it.each(LANGS)("install_commands_match_the_readme: %s", (lang) => {
  const readme = read("README.md");
  const commands = blocks(doc(lang, "install").body);
  expect(commands).toHaveLength(2);
  for (const command of commands) expect(readme).toContain(command);
  expect(doc(lang, "install").body).toContain(
    `Pastevia_${VERSION}_x64-setup.exe`,
  );
});

it.each(LANGS)("setup_commands_match_the_readme: %s", (lang) => {
  const [setup] = blocks(page(lang, "open-source").body);
  expect(read("README.md")).toContain(setup);
});

it.each(LANGS)("ports_and_limits_match_the_code: %s", (lang) => {
  const install = doc(lang, "install").body;
  const core = "src-core/src";
  expect(install).toContain(
    `TCP ${number(`${core}/discovery.rs`, "DEFAULT_PORT")}`,
  );
  expect(install).toContain(
    `TCP ${number(`${core}/pairing_session.rs`, "PAIR_PORT")}`,
  );
  const sizes = [
    `${number(`${core}/commands.rs`, "MAX_TEXT_BYTES") / KIB} KiB`,
    `${number("src-core/proto/src/mime.rs", "MAX_IMAGE_BYTES") / MIB} MiB`,
    `${number("src-core/rich/src/lib.rs", "MAX_TEXT") / KIB} KiB`,
    `${number("src-core/proto/src/mime.rs", "MAX_FILE_BYTES") / MIB} MiB`,
  ];
  expect(TEXT[lang].carries.map((row) => row[1])).toEqual(sizes);
  for (const size of sizes) expect(doc(lang, "sending").body).toContain(size);
  expect(read(`${core}/history.rs`)).toContain("[1, 7, 30]");
  expect(number(`${core}/sync.rs`, "INBOX_CAP")).toBe(50);
  expect(doc(lang, "data").body).toMatch(/50[\s\S]*1, 7 (หรือ|or) 30/);
});

it("button_names_in_the_docs_exist_in_the_app", async () => {
  const app = read("src-app/i18n.ts");
  const web = read("src-app/i18n.ts").split("const en: Messages")[0];
  for (const lang of LANGS) {
    const names = DOCS.flatMap((name) =>
      name === "self-host-relay"
        ? []
        : [...doc(lang, name).body.matchAll(/\*\*(.+?)\*\*/g)].map((m) => m[1]),
    );
    expect(names.length).toBeGreaterThan(10);
    for (const name of names) {
      expect(lang === "th" ? web : app).toContain(`"${name}"`);
    }
  }
});

it("both_languages_have_the_same_anchors", () => {
  const ids = (lang: Lang, name: string) =>
    sections(page(lang, name).body).map((s) => s.id);
  for (const name of [
    ...DOCS.filter((d) => d !== "self-host-relay").map((d) => `docs/${d}`),
    "security",
    "open-source",
  ]) {
    expect(ids("en", name)).toEqual(ids("th", name));
  }
  const questions = (lang: Lang) =>
    sections(page(lang, "faq").body)
      .filter((s) => s.level === 2)
      .map((s) => s.id);
  expect(questions("en")).toEqual(questions("th"));
});

it.each(LANGS)("every_answer_links_to_a_document: %s", (lang) => {
  const answers = sections(page(lang, "faq").body).filter((s) => s.level === 2);
  for (const { id, body } of answers) {
    if (id !== "free") expect(body, id).toContain("](/docs/");
  }
});

it.each(LANGS)("every_security_section_names_its_source: %s", (lang) => {
  for (const { id, body } of sections(page(lang, "security").body)) {
    expect(body, id).toMatch(/\n(ที่มา|Sources?): \[.+\]\(repo:/);
  }
  expect(page(lang, "security").updated).toMatch(/^\d{4}-\d\d-\d\d$/);
});

it("content_has_no_real_address_or_leftover_placeholder", () => {
  for (const lang of LANGS) {
    const text = all(lang);
    expect(text).not.toContain("{{version}}");
    const addresses = text.match(/\b\d{1,3}(\.\d{1,3}){3}\b/g) ?? [];
    expect(new Set(addresses)).toEqual(new Set(["127.0.0.1"]));
  }
});

it("search_covers_every_document_and_points_to_sections", () => {
  for (const lang of LANGS) {
    const entries = searchIndex(lang);
    expect(new Set(entries.map((e) => e.page)).size).toBe(DOCS.length);
    expect(entries.every((e) => e.text.length > 0)).toBe(true);
  }
  expect(() => page("th", "missing")).toThrow("no content");
});
