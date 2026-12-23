import { expect, it } from "vitest";
import {
  link,
  parsePage,
  renderNotes,
  renderPage,
  sections,
  slug,
} from "./markdown.ts";

it("notes_never_render_html_or_scripts", () => {
  const html = renderNotes(
    [
      "<script>alert(1)</script>",
      '<img src="https://evil.example/x.png" onerror="alert(1)">',
      "![pixel](https://evil.example/pixel.png)",
      "[run](javascript:alert(1)) [data](data:text/html,x) [plain](http://a.example)",
      "`</code><script>alert(2)</script>`",
    ].join("\n\n"),
  );
  document.body.innerHTML = html;
  expect(document.querySelectorAll("script, img, [onerror]")).toHaveLength(0);
  for (const a of document.querySelectorAll("a")) {
    expect(a.getAttribute("href")).toMatch(/^https:/);
  }
  expect(document.body.textContent).toContain("<script>alert(1)</script>");
});

it("notes_headings_sit_below_the_version_heading", () => {
  expect(renderNotes("# A\n\n## B\n\n###### C")).toBe(
    "<h2>A</h2>\n<h3>B</h3>\n<h6>C</h6>\n",
  );
});

it("page_links_follow_the_language_and_the_repository", () => {
  expect(link("en", "/docs/data/#erase")).toBe("/en/docs/data/#erase");
  expect(link("th", "/docs/data/")).toBe("/docs/data/");
  expect(link("th", "repo:LICENSE")).toBe(
    "https://github.com/patkam/pastevia/blob/main/LICENSE",
  );
  const { html } = renderPage("en", "[a](/faq/) [b](javascript:alert) [c](#x)");
  expect(html).toContain('<a href="/en/faq/">a</a>');
  expect(html).toContain('<a href="#x">c</a>');
  expect(html).not.toContain('href="javascript');
});

it("headings_take_a_given_id_or_one_from_their_text", () => {
  const { html, headings } = renderPage(
    "en",
    "## Ports `x` {#ports}\n\n## ตั้งค่า: แอป",
  );
  expect(headings).toEqual([
    { id: "ports", level: 2, text: "Ports x" },
    { id: "ตั้งค่า-แอป", level: 2, text: "ตั้งค่า: แอป" },
  ]);
  expect(html).toContain('<h2 id="ports">Ports <code>x</code></h2>');
  expect(slug("4. A (b)")).toBe("4-a-b");
});

it("sections_match_rendered_headings_and_skip_code", () => {
  const source =
    "intro\n\n# A\n\nx\n\n```sh\n# not a heading\n```\n\n## B `c` {#b}\n\ny";
  const found = sections(source);
  expect(found.map(({ id, level, text }) => ({ id, level, text }))).toEqual(
    renderPage("en", source).headings,
  );
  expect(found[0].body).toContain("# not a heading");
});

it("text_for_search_joins_lines_and_keeps_code", () => {
  expect(renderPage("en", "a\nb `c`\n\n```sh\nrun\n```").text).toBe(
    "a b c run\n",
  );
});

it("page_needs_front_matter_with_title_and_summary", () => {
  expect(() => parsePage("# no")).toThrow("front matter");
  expect(() => parsePage("---\ntitle: a\n---\nb")).toThrow("summary");
});
