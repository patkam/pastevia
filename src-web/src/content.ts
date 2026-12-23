import root from "../../package.json" with { type: "json" };
import relayGuide from "../../relay/README.md?raw";
import { type Page, parsePage, renderPage, sections } from "./markdown.ts";
import { DOCS, type Doc, href, type Lang } from "./site.ts";

const files = import.meta.glob<string>("../content/**/*.md", {
  query: "?raw",
  import: "default",
  eager: true,
});

const TASK_NUMBER = / \(PV-\d+\)/g;

const relayPage = `---
title: ตั้ง relay เอง
summary: ติดตั้ง relay ด้วย Docker หรือ Podman และอนุญาตอุปกรณ์ของคุณ
---
${relayGuide
  .replaceAll("\r\n", "\n")
  .replace(/^# .*\n/, "")
  .replace(TASK_NUMBER, "")}`;

export const VERSION = root.version;

export function page(lang: Lang, name: string): Page {
  const source =
    lang === "th" && name === "docs/self-host-relay"
      ? relayPage
      : files[`../content/${lang}/${name}.md`];
  if (source === undefined) throw new Error(`no content for ${lang}/${name}`);
  return parsePage(source.replaceAll("{{version}}", VERSION));
}

export const doc = (lang: Lang, name: Doc) => page(lang, `docs/${name}`);

export type SearchEntry = {
  url: string;
  page: string;
  heading: string;
  text: string;
};

export function searchIndex(lang: Lang): SearchEntry[] {
  return DOCS.flatMap((name) => {
    const { title, summary, body } = doc(lang, name);
    const url = href(lang, `/docs/${name}/`);
    return [
      { url, page: title, heading: title, text: summary },
      ...sections(body).map((s) => ({
        url: `${url}#${s.id}`,
        page: title,
        heading: s.text,
        text: renderPage(lang, s.body).text,
      })),
    ];
  });
}
