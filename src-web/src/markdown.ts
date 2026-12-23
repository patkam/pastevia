import MarkdownIt from "markdown-it";
import { href, type Lang, REPO } from "./site.ts";

export type Heading = { id: string; level: number; text: string };
export type Section = Heading & { body: string };
export type Rendered = { html: string; headings: Heading[]; text: string };
export type Page = {
  title: string;
  summary: string;
  updated?: string;
  body: string;
};

type Tokens = ReturnType<MarkdownIt["parse"]>;

const ID = /\s*\{#([a-z0-9-]+)\}$/;

export function slug(text: string): string {
  return text
    .toLowerCase()
    .replace(/[^\p{L}\p{M}\p{N}\s-]/gu, "")
    .trim()
    .replace(/\s+/g, "-");
}

function base(): MarkdownIt {
  const md = new MarkdownIt({ html: false }).disable("image");
  md.renderer.rules.table_open = () =>
    '<div class="scroll" tabindex="0"><table>';
  md.renderer.rules.table_close = () => "</table></div>";
  md.renderer.rules.fence = (tokens, i) =>
    `<pre tabindex="0"><code>${md.utils.escapeHtml(tokens[i].content)}</code></pre>`;
  return md;
}

function plain(tokens: Tokens): string {
  return tokens
    .map((t) => {
      if (t.children) return plain(t.children);
      return t.type === "softbreak" ? " " : t.content;
    })
    .join("");
}

function takeHeadings(tokens: Tokens): Heading[] {
  const headings: Heading[] = [];
  tokens.forEach((token, i) => {
    if (token.type !== "heading_open") return;
    const inline = tokens[i + 1];
    const last = inline.children?.at(-1);
    const id = last?.content.match(ID)?.[1];
    if (last && id) last.content = last.content.replace(ID, "");
    const text = plain([inline]);
    const heading = {
      id: id ?? slug(text),
      level: Number(token.tag.slice(1)),
      text,
    };
    token.attrSet("id", heading.id);
    headings.push(heading);
  });
  return headings;
}

export function link(lang: Lang, target: string): string {
  if (target.startsWith("repo:")) {
    return `${REPO}/blob/main/${target.slice(5)}`;
  }
  return target.startsWith("/") ? href(lang, target) : target;
}

export function renderPage(lang: Lang, source: string): Rendered {
  const md = base();
  md.validateLink = (url) => /^(https:\/\/|\/|#|repo:)/.test(url);
  const tokens = md.parse(source, {});
  const headings = takeHeadings(tokens);
  for (const token of tokens.flatMap((t) => t.children ?? [])) {
    if (token.type === "link_open") {
      token.attrSet("href", link(lang, String(token.attrGet("href"))));
    }
  }
  const text = tokens
    .filter((t) => t.type === "inline" || t.type === "fence")
    .map((t) => plain([t]))
    .join(" ");
  return { html: md.renderer.render(tokens, md.options, {}), headings, text };
}

export function renderNotes(source: string): string {
  const md = base();
  md.validateLink = (url) => url.startsWith("https://");
  const tokens = md.parse(source, {});
  for (const token of tokens) {
    if (/^heading_(open|close)$/.test(token.type)) {
      token.tag = `h${Math.min(6, Number(token.tag.slice(1)) + 1)}`;
    }
  }
  return md.renderer.render(tokens, md.options, {});
}

export function parsePage(source: string): Page {
  const [, head, body] =
    source.match(/^---\n([\s\S]*?)\n---\n([\s\S]*)$/) ?? [];
  if (head === undefined) throw new Error("page has no front matter");
  const fields = Object.fromEntries(
    head.split("\n").map((line) => {
      const at = line.indexOf(": ");
      return [line.slice(0, at), line.slice(at + 2)];
    }),
  );
  if (!fields.title || !fields.summary) {
    throw new Error("page needs a title and a summary");
  }
  return {
    title: fields.title,
    summary: fields.summary,
    updated: fields.updated,
    body,
  };
}

export function sections(source: string): Section[] {
  const found: Section[] = [];
  let inFence = false;
  for (const line of source.split("\n")) {
    if (line.startsWith("```")) inFence = !inFence;
    const match = inFence ? null : line.match(/^(#{1,6}) (.+)$/);
    if (match) {
      const id = match[2].match(ID)?.[1];
      const text = plain(
        new MarkdownIt().parseInline(match[2].replace(ID, ""), {}),
      );
      found.push({
        id: id ?? slug(text),
        level: match[1].length,
        text,
        body: "",
      });
    } else if (found.length > 0) {
      const last = found[found.length - 1];
      last.body += `${line}\n`;
    }
  }
  return found;
}
