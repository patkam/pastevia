import { invoke } from "@tauri-apps/api/core";
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { Button } from "@/components/ui/button";
import { useFocusReturn } from "./focus";
import { explain, useMessages } from "./i18n";

type Incoming = {
  id: number;
  from: string;
  text: string;
  fav: boolean;
  links?: string[] | null;
};

const POLL_MS = 2000;

const fold = (s: string) => s.normalize("NFKC").toLowerCase();

const BRIEF = 30;

function brief(text: string) {
  const chars = Array.from(text.replace(/\s+/g, " ").trim());
  return chars.length > BRIEF
    ? `${chars.slice(0, BRIEF).join("")}…`
    : chars.join("");
}

const SHOWN_LINES = 6;

function IncomingText({ text }: { text: string }) {
  const m = useMessages();
  const box = useRef<HTMLParagraphElement>(null);
  const [open, setOpen] = useState(false);
  const [hidden, setHidden] = useState(0);

  useLayoutEffect(() => {
    const p = box.current;
    if (!p || open) return;
    const measure = () => {
      const { clientHeight, scrollHeight } = p;
      const line = clientHeight / SHOWN_LINES;
      setHidden(
        scrollHeight > clientHeight
          ? Math.max(1, Math.round((scrollHeight - clientHeight) / line))
          : 0,
      );
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(p);
    return () => observer.disconnect();
  }, [open]);

  return (
    <>
      <p
        ref={box}
        className={`whitespace-pre-wrap break-words ${open ? "" : "line-clamp-6"}`}
      >
        {text}
      </p>
      {hidden > 0 && (
        <Button
          variant="outline"
          size="sm"
          className="mt-1"
          aria-expanded={open}
          onClick={() => setOpen(!open)}
        >
          {open ? m.showLess : m.showMore(hidden)}
        </Button>
      )}
    </>
  );
}

export function IncomingList() {
  const m = useMessages();
  const [items, setItems] = useState<Incoming[]>([]);
  const [unavailable, setUnavailable] = useState(false);
  const [copied, setCopied] = useState(false);
  const [failed, setFailed] = useState(false);
  const [clearFailed, setClearFailed] = useState(false);
  const [query, setQuery] = useState("");
  const [itemError, setItemError] = useState<string | null>(null);
  const holdFocus = useFocusReturn("incoming-heading");

  const refresh = useCallback(
    () =>
      invoke<Incoming[]>("list_incoming").then(
        (list) => {
          setItems(list);
          setUnavailable(false);
        },
        () => setUnavailable(true),
      ),
    [],
  );

  useEffect(() => {
    refresh();
    const timer = setInterval(refresh, POLL_MS);
    return () => clearInterval(timer);
  }, [refresh]);

  async function change(cmd: string, args: Record<string, unknown>) {
    holdFocus();
    try {
      await invoke(cmd, args);
      setItemError(null);
      await refresh();
    } catch (e) {
      setItemError(String(e));
    }
  }

  const q = fold(query.trim());
  const shown = q
    ? items.filter((i) => fold(i.text).includes(q) || fold(i.from).includes(q))
    : items;

  async function copy({ id, text, links }: Incoming) {
    try {
      await (links
        ? invoke("copy_incoming", { id })
        : invoke("write_clipboard", { text }));
      setFailed(false);
      setCopied(true);
    } catch {
      setCopied(false);
      setFailed(true);
    }
  }

  async function clear() {
    holdFocus();
    try {
      await invoke("clear_incoming");
      setItems([]);
      setCopied(false);
      setClearFailed(false);
      setItemError(null);
    } catch {
      setClearFailed(true);
    }
  }

  return (
    <section aria-labelledby="incoming-heading" className="flex flex-col gap-2">
      <div className="flex items-center gap-2">
        <h2 id="incoming-heading" tabIndex={-1} className="flex-1">
          {m.incoming}
        </h2>
        {items.length > 0 && (
          <Button variant="ghost" size="sm" onClick={clear}>
            {m.clearIncoming}
          </Button>
        )}
      </div>
      {items.length > 0 && (
        <input
          type="search"
          aria-label={m.searchIncoming}
          placeholder={m.searchIncoming}
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          className="rounded-md border px-2 py-1 text-sm"
        />
      )}
      {items.length === 0 ? (
        <p className="text-sm text-muted-foreground">{m.noIncoming}</p>
      ) : shown.length === 0 ? (
        <p className="text-sm text-muted-foreground">{m.noSearchMatch}</p>
      ) : (
        <ul className="flex flex-col border-t">
          {shown.map((msg) => (
            <li key={msg.id} className="flex items-start gap-2 border-b py-3">
              <div className="min-w-0 flex-1">
                <p className="text-xs font-medium text-muted-foreground">
                  {msg.from}
                </p>
                <IncomingText text={msg.text} />
                {msg.links && msg.links.length > 0 && (
                  <div className="mt-2 text-xs text-muted-foreground">
                    <p>{m.links(msg.links.length)}</p>
                    <ul className="max-h-24 overflow-y-auto break-all">
                      {msg.links.map((target) => (
                        <li key={target}>{target}</li>
                      ))}
                    </ul>
                  </div>
                )}
              </div>
              <Button
                variant="ghost"
                size="sm"
                aria-label={m.favoriteFrom(msg.from, brief(msg.text))}
                aria-pressed={msg.fav}
                onClick={() =>
                  change("favorite_incoming", { id: msg.id, on: !msg.fav })
                }
              >
                {msg.fav ? "★" : "☆"}
              </Button>
              <Button
                variant="outline"
                size="sm"
                aria-label={m.copyFrom(msg.from)}
                onClick={() => copy(msg)}
              >
                {m.copy}
              </Button>
              <Button
                variant="ghost"
                size="sm"
                aria-label={m.deleteFrom(msg.from, brief(msg.text))}
                onClick={() => change("remove_incoming", { id: msg.id })}
              >
                ✕
              </Button>
            </li>
          ))}
        </ul>
      )}
      {copied && (
        <p role="status" className="text-sm">
          {m.copied}
        </p>
      )}
      {unavailable && (
        <p role="alert" className="text-sm text-destructive">
          {m.incomingUnavailable}
        </p>
      )}
      {clearFailed && (
        <p role="alert" className="text-sm text-destructive">
          {m.clearFailed}
        </p>
      )}
      {itemError !== null && (
        <p role="alert" className="text-sm text-destructive">
          {explain(m, { code: itemError, fallback: "itemFailed" })}
        </p>
      )}
      {failed && (
        <p role="alert" className="text-sm text-destructive">
          {m.clipboardUnavailable}
        </p>
      )}
    </section>
  );
}

type ImageInfo = {
  id: number;
  from: string;
  mime: string;
  size: number;
  width: number;
  height: number;
};

export function ImageList() {
  const m = useMessages();
  const [items, setItems] = useState<ImageInfo[]>([]);
  const [previews, setPreviews] = useState<Record<number, string>>({});
  const [copied, setCopied] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const asked = useRef(new Set<number>());
  const holdFocus = useFocusReturn("images-heading");

  const refresh = useCallback(
    () => invoke<ImageInfo[]>("list_images").then(setItems, () => setItems([])),
    [],
  );

  useEffect(() => {
    refresh();
    const timer = setInterval(refresh, POLL_MS);
    return () => clearInterval(timer);
  }, [refresh]);

  useEffect(() => {
    const ids = new Set(items.map((i) => i.id));
    for (const id of asked.current) {
      if (!ids.has(id)) asked.current.delete(id);
    }
    setPreviews((p) =>
      Object.fromEntries(Object.entries(p).filter(([k]) => ids.has(Number(k)))),
    );
    for (const id of ids) {
      if (asked.current.has(id)) continue;
      asked.current.add(id);
      invoke<string>("image_preview", { id }).then(
        (url) => setPreviews((p) => ({ ...p, [id]: url })),
        () => {},
      );
    }
  }, [items]);

  async function act(cmd: string, id: number) {
    holdFocus();
    try {
      await invoke(cmd, { id });
      setError(null);
      setCopied(cmd === "copy_image");
      await refresh();
    } catch (e) {
      setCopied(false);
      setError(String(e));
    }
  }

  if (items.length === 0) return null;
  return (
    <section aria-labelledby="images-heading" className="flex flex-col gap-2">
      <h2 id="images-heading" tabIndex={-1}>
        {m.images}
      </h2>
      <ul className="flex flex-col border-t">
        {items.map((img) => (
          <li key={img.id} className="flex items-start gap-2 border-b py-3">
            <img
              alt={m.imageFrom(img.from)}
              src={previews[img.id]}
              className="h-20 w-20 rounded object-contain"
            />
            <div className="min-w-0 flex-1">
              <p className="text-xs font-medium text-muted-foreground">
                {img.from}
              </p>
              <p className="text-sm">
                {`${img.width}×${img.height} · ${Math.ceil(img.size / 1024)} KiB`}
              </p>
            </div>
            <Button
              variant="outline"
              size="sm"
              aria-label={m.copyImageFrom(img.from)}
              onClick={() => act("copy_image", img.id)}
            >
              {m.copy}
            </Button>
            <Button
              variant="ghost"
              size="sm"
              aria-label={m.deleteImageFrom(img.from)}
              onClick={() => act("remove_image", img.id)}
            >
              ✕
            </Button>
          </li>
        ))}
      </ul>
      {copied && (
        <p role="status" className="text-sm">
          {m.copied}
        </p>
      )}
      {error !== null && (
        <p role="alert" className="text-sm text-destructive">
          {explain(m, { code: error, fallback: "itemFailed" })}
        </p>
      )}
    </section>
  );
}

type FileInfo = { id: number; from: string; name: string; size: number };

export function FileList() {
  const m = useMessages();
  const [items, setItems] = useState<FileInfo[]>([]);
  const [busy, setBusy] = useState(false);
  const [saved, setSaved] = useState("");
  const holdFocus = useFocusReturn("files-heading");
  const [error, setError] = useState<string | null>(null);

  const refresh = useCallback(
    () => invoke<FileInfo[]>("list_files").then(setItems, () => setItems([])),
    [],
  );

  useEffect(() => {
    refresh();
    const timer = setInterval(refresh, POLL_MS);
    return () => clearInterval(timer);
  }, [refresh]);

  async function act(cmd: string, { id, name }: FileInfo) {
    holdFocus();
    setBusy(true);
    setSaved("");
    setError(null);
    try {
      if (await invoke(cmd, { id })) setSaved(name);
    } catch (e) {
      setError(String(e));
    }
    await refresh();
    setBusy(false);
  }

  if (items.length === 0 && !saved && error === null) return null;
  return (
    <section aria-labelledby="files-heading" className="flex flex-col gap-2">
      <h2 id="files-heading" tabIndex={-1}>
        {m.files}
      </h2>
      {items.length > 0 && (
        <ul className="flex flex-col border-t">
          {items.map((file) => (
            <li key={file.id} className="flex items-start gap-2 border-b py-3">
              <div className="min-w-0 flex-1">
                <p className="text-xs font-medium text-muted-foreground">
                  {file.from}
                </p>
                <p className="break-all">{file.name}</p>
                <p className="text-sm text-muted-foreground">
                  {`${Math.ceil(file.size / 1024)} KiB`}
                </p>
              </div>
              <Button
                variant="outline"
                size="sm"
                aria-label={m.saveFile(file.name)}
                disabled={busy}
                onClick={() => act("save_file", file)}
              >
                {m.save}
              </Button>
              <Button
                variant="ghost"
                size="sm"
                aria-label={m.deleteFile(file.name)}
                disabled={busy}
                onClick={() => act("remove_file", file)}
              >
                ✕
              </Button>
            </li>
          ))}
        </ul>
      )}
      {saved && (
        <p role="status" className="text-sm">
          {m.savedFile(saved)}
        </p>
      )}
      {error !== null && (
        <p role="alert" className="text-sm text-destructive">
          {explain(m, { code: error, fallback: "itemFailed" })}
        </p>
      )}
    </section>
  );
}

export function HistorySetting() {
  const m = useMessages();
  const [on, setOn] = useState(false);
  const [days, setDays] = useState(7);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    invoke<boolean>("history_enabled").then(setOn, () => {});
    invoke<number>("history_days").then(setDays, () => {});
  }, []);

  async function choose(next: number) {
    try {
      await invoke("set_history_days", { days: next });
      setDays(next);
      setError(null);
    } catch (e) {
      setError(String(e));
    }
  }

  async function toggle(next: boolean) {
    try {
      await invoke("set_history", { on: next });
      setOn(next);
      setError(null);
    } catch (e) {
      setError(String(e));
    }
  }

  return (
    <div className="flex flex-col gap-2">
      <label className="flex items-center gap-2 text-sm font-semibold">
        <input
          type="checkbox"
          aria-describedby="history-hint"
          checked={on}
          onChange={(e) => toggle(e.target.checked)}
        />
        {m.keepHistory}
      </label>
      <p id="history-hint" className="text-sm text-muted-foreground">
        {m.keepHistoryHint}
      </p>
      <label className="flex items-center gap-2 text-sm">
        {m.historyDays}
        <select
          value={days}
          disabled={!on}
          onChange={(e) => choose(Number(e.target.value))}
        >
          <option value={1}>{m.days1}</option>
          <option value={7}>{m.days7}</option>
          <option value={30}>{m.days30}</option>
        </select>
      </label>
      {error !== null && (
        <p role="alert" className="text-sm text-destructive">
          {explain(m, { code: error, fallback: "historyFailed" })}
        </p>
      )}
    </div>
  );
}
