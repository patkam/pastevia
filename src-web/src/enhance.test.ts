import { fireEvent, waitFor } from "@testing-library/dom";
import { beforeEach, expect, it, vi } from "vitest";
import type { SearchEntry } from "./content.ts";
import {
  detectOs,
  findEntries,
  openTarget,
  snippet,
  startClient,
  startSearch,
} from "./enhance.ts";

const WINDOWS = "Mozilla/5.0 (Windows NT 10.0; Win64; x64)";
const MAC = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)";

const entry = (heading: string, text = ""): SearchEntry => ({
  url: `/docs/a/#${heading}`,
  page: "Pairing",
  heading,
  text,
});

const nav = (userAgent: string, maxTouchPoints = 0) =>
  ({ userAgent, maxTouchPoints }) as Navigator;

const searchBox = () => {
  document.body.innerHTML = `<search hidden data-search="/s.json" data-none="none" data-failed="failed" data-count="results">
    <input type="search"><p role="status"></p><ul></ul></search>`;
  return document.querySelector("search") as HTMLElement;
};

const type = (box: HTMLElement, value: string) =>
  fireEvent.input(box.querySelector("input") as HTMLElement, {
    target: { value },
  });

beforeEach(() => {
  window.location.hash = "";
});

it("system_is_found_from_the_user_agent", () => {
  expect(detectOs(WINDOWS, 10)).toBe("windows");
  expect(detectOs(MAC, 0)).toBe("macos");
  expect(detectOs(MAC, 5)).toBe("ios");
  expect(detectOs("Mozilla/5.0 (Linux; Android 15)", 5)).toBe("android");
  expect(detectOs("Mozilla/5.0 (X11; Linux x86_64)", 0)).toBe("linux");
  expect(detectOs("Mozilla/5.0 (iPhone; CPU iPhone OS 18_0)", 5)).toBe("ios");
  expect(detectOs("curl/8", 0)).toBeNull();
});

it("own_system_moves_to_the_top_of_the_downloads", () => {
  document.body.innerHTML = `<ul>
    <li data-os="windows"><p class="your-system" hidden></p></li>
    <li data-os="macos"><p class="your-system" hidden></p></li></ul>`;
  startClient(document, nav(MAC), vi.fn());
  const rows = [...document.querySelectorAll<HTMLElement>("li")];
  expect(rows.map((r) => r.dataset.os)).toEqual(["macos", "windows"]);
  expect(rows.map((r) => r.querySelector("p")?.hidden)).toEqual([false, true]);
});

it("link_to_an_answer_opens_it", () => {
  document.body.innerHTML =
    '<details><div id="free"></div></details><p id="other"></p>';
  const details = document.querySelector("details") as HTMLDetailsElement;
  details.scrollIntoView = vi.fn();
  openTarget(document, "");
  openTarget(document, "#other");
  openTarget(document, "#missing");
  expect(details.open).toBe(false);
  startClient(document, nav(WINDOWS), vi.fn());
  window.location.hash = "#free";
  window.dispatchEvent(new HashChangeEvent("hashchange"));
  expect(details.open).toBe(true);
  openTarget(document, "#free");
  expect(details.scrollIntoView).toHaveBeenCalledOnce();
});

it("search_puts_heading_matches_first_and_needs_every_word", () => {
  const entries = [
    entry("Ports", "relay firewall"),
    entry("Relay", "x"),
    entry("Other", "relay"),
  ];
  expect(findEntries(entries, "RELAY").map((e) => e.heading)).toEqual([
    "Relay",
    "Ports",
    "Other",
  ]);
  expect(findEntries(entries, "relay fire").map((e) => e.heading)).toEqual([
    "Ports",
  ]);
  expect(findEntries(entries, "  ")).toEqual([]);
});

it("snippet_shows_the_text_around_the_match", () => {
  const text = `${"a".repeat(100)} relay ${"b".repeat(200)}`;
  expect(snippet(text, "relay")).toMatch(/^…a+ relay b+…$/);
  expect(snippet("short relay", "relay")).toBe("short relay");
  expect(snippet("no match", "relay")).toBe("no match");
});

it("search_shows_results_as_text_and_loads_once", async () => {
  const box = searchBox();
  const load = vi.fn(async () =>
    Response.json([entry("<b>relay</b>", "text"), entry("Pairing", "relay")]),
  );
  startClient(document, nav(WINDOWS), load);
  expect(box.hidden).toBe(false);
  expect(load).not.toHaveBeenCalled();
  type(box, "relay");
  await waitFor(() => expect(box.querySelectorAll("a")).toHaveLength(2));
  expect(box.querySelector("b")).toBeNull();
  expect(box.querySelector("a")?.textContent).toBe("Pairing: <b>relay</b>");
  expect(box.querySelectorAll("a")[1].textContent).toBe("Pairing");
  expect(box.querySelector("p")?.textContent).toBe("2 results");
  type(box, "zzz");
  await waitFor(() => expect(box.querySelector("p")?.textContent).toBe("none"));
  type(box, " ");
  await waitFor(() => expect(box.querySelector("p")?.textContent).toBe(""));
  expect(load).toHaveBeenCalledOnce();
});

it("search_keeps_only_the_newest_query", async () => {
  const box = searchBox();
  startSearch(
    box,
    vi.fn(async () => Response.json([entry("one"), entry("two")])),
  );
  type(box, "one");
  type(box, "two");
  await waitFor(() => expect(box.querySelectorAll("a")).toHaveLength(1));
  expect(box.querySelector("a")?.textContent).toBe("Pairing: two");
});

it("search_reports_a_failed_load_and_tries_again", async () => {
  const box = searchBox();
  const load = vi
    .fn()
    .mockResolvedValueOnce(new Response("", { status: 500 }))
    .mockResolvedValueOnce(Response.json([entry("relay")]));
  startSearch(box, load);
  type(box, "rel");
  await waitFor(() =>
    expect(box.querySelector("p")?.textContent).toBe("failed"),
  );
  type(box, "relay");
  await waitFor(() => expect(box.querySelectorAll("a")).toHaveLength(1));
});

it("search_box_without_its_parts_is_left_hidden", () => {
  document.body.innerHTML = "<search hidden data-search></search>";
  const box = document.querySelector("search") as HTMLElement;
  startSearch(box, vi.fn());
  expect(box.hidden).toBe(true);
});
