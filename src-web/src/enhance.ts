import type { SearchEntry } from "./content.ts";
import type { Os } from "./releases.ts";

const MAX_RESULTS = 8;
const AROUND = 60;

const SYSTEMS: [RegExp, Os][] = [
  [/android/i, "android"],
  [/iphone|ipad|ipod/i, "ios"],
  [/windows/i, "windows"],
  [/mac os x|macintosh/i, "macos"],
  [/linux|x11/i, "linux"],
];

export function detectOs(agent: string, touchPoints: number): Os | null {
  const os = SYSTEMS.find(([pattern]) => pattern.test(agent))?.[1] ?? null;
  return os === "macos" && touchPoints > 1 ? "ios" : os;
}

export function markSystem(doc: Document, nav: Navigator) {
  const os = detectOs(nav.userAgent, nav.maxTouchPoints);
  const row = doc.querySelector(`[data-os="${os}"]`);
  const note = row?.querySelector<HTMLElement>(".your-system");
  if (!row || !note) return;
  note.hidden = false;
  row.parentElement?.prepend(row);
}

export function openTarget(doc: Document, hash: string) {
  const answer = hash && doc.getElementById(decodeURIComponent(hash.slice(1)));
  const details = answer ? answer.closest("details") : null;
  if (!details || details.open) return;
  details.open = true;
  details.scrollIntoView();
}

export function findEntries(
  entries: SearchEntry[],
  query: string,
): SearchEntry[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  if (words.length === 0) return [];
  const has = (text: string) =>
    words.every((word) => text.toLowerCase().includes(word));
  const inHeading = entries.filter((e) => has(e.heading));
  const inText = entries.filter(
    (e) => !inHeading.includes(e) && has(`${e.page} ${e.heading} ${e.text}`),
  );
  return [...inHeading, ...inText].slice(0, MAX_RESULTS);
}

export function snippet(text: string, query: string): string {
  const word = query.toLowerCase().trim().split(/\s+/)[0];
  const at = Math.max(0, text.toLowerCase().indexOf(word));
  const from = at > AROUND ? at - AROUND / 2 : 0;
  const cut = text.slice(from, from + 2 * AROUND).trim();
  const before = from > 0 ? "…" : "";
  return `${before}${cut}${from + 2 * AROUND < text.length ? "…" : ""}`;
}

export function startSearch(box: HTMLElement, load: typeof fetch) {
  const input = box.querySelector("input");
  const status = box.querySelector('[role="status"]');
  const list = box.querySelector("ul");
  if (!input || !status || !list) return;
  const doc = box.ownerDocument;
  let entries: Promise<SearchEntry[]> | null = null;

  const read = async () => {
    const response = await load(`${box.dataset.search}`);
    if (!response.ok) throw new Error(`search answered ${response.status}`);
    return (await response.json()) as SearchEntry[];
  };

  const show = async () => {
    const query = input.value;
    entries ??= read();
    let found: SearchEntry[];
    try {
      found = findEntries(await entries, query);
    } catch {
      entries = null;
      list.replaceChildren();
      status.textContent = `${box.dataset.failed}`;
      return;
    }
    if (query !== input.value) return;
    list.replaceChildren(
      ...found.map((entry) => {
        const item = doc.createElement("li");
        const link = doc.createElement("a");
        const about = doc.createElement("span");
        link.href = entry.url;
        link.textContent =
          entry.heading === entry.page
            ? entry.page
            : `${entry.page}: ${entry.heading}`;
        about.textContent = snippet(entry.text, query);
        item.append(link, about);
        return item;
      }),
    );
    const count = `${found.length} ${box.dataset.count}`;
    status.textContent = query.trim()
      ? found.length > 0
        ? count
        : `${box.dataset.none}`
      : "";
  };

  input.addEventListener("input", show);
  box.hidden = false;
}

export function startClient(doc: Document, nav: Navigator, load: typeof fetch) {
  const view = doc.defaultView;
  markSystem(doc, nav);
  for (const box of doc.querySelectorAll<HTMLElement>("[data-search]")) {
    startSearch(box, load);
  }
  const open = () => openTarget(doc, view?.location.hash ?? "");
  view?.addEventListener("hashchange", open);
  open();
}
