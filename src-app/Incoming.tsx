import { invoke } from "@tauri-apps/api/core";
import { Star, X } from "lucide-react";
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  NativeSelect,
  NativeSelectOption,
} from "@/components/ui/native-select";
import { Panel } from "@/components/ui/panel";
import { Switch } from "@/components/ui/switch";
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

function IncomingText({ text, selected }: { text: string; selected: boolean }) {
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
        {selected ? (
          <mark className="rounded-xs bg-selection box-decoration-clone text-selection-foreground">
            {text}
          </mark>
        ) : (
          text
        )}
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
  const [copied, setCopied] = useState<number | null>(null);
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
      setCopied(id);
    } catch {
      setCopied(null);
      setFailed(true);
    }
  }

  async function clear() {
    holdFocus();
    try {
      await invoke("clear_incoming");
      setItems([]);
      setCopied(null);
      setClearFailed(false);
      setItemError(null);
    } catch {
      setClearFailed(true);
    }
  }

  const notices = (copied !== null ||
    unavailable ||
    clearFailed ||
    itemError !== null ||
    failed) && (
    <div className="flex w-full flex-col gap-1">
      {copied !== null && (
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
    </div>
  );

  return (
    <Panel
      id="incoming-heading"
      title={m.incoming}
      actions={
        items.length > 0 && (
          <Button variant="ghost" size="sm" onClick={clear}>
            {m.clearIncoming}
          </Button>
        )
      }
      toolbar={
        items.length > 0 && (
          <Input
            type="search"
            aria-label={m.searchIncoming}
            placeholder={m.searchIncoming}
            value={query}
            onChange={(e) => setQuery(e.target.value)}
          />
        )
      }
      footer={notices}
      className="boxed:min-h-[44%] boxed:flex-1"
    >
      {items.length === 0 ? (
        <p className="text-sm text-muted-foreground">{m.noIncoming}</p>
      ) : shown.length === 0 ? (
        <p className="text-sm text-muted-foreground">{m.noSearchMatch}</p>
      ) : (
        <ul className="-my-3 flex flex-col divide-y divide-hairline">
          {shown.map((msg) => (
            <li key={msg.id} className="py-3">
              <div className="flex items-center gap-1">
                <p className="min-w-0 flex-1 truncate text-xs text-muted-foreground">
                  {msg.from}
                </p>
                <Button
                  variant="ghost"
                  size="sm"
                  aria-label={m.favoriteFrom(msg.from, brief(msg.text))}
                  aria-pressed={msg.fav}
                  onClick={() =>
                    change("favorite_incoming", { id: msg.id, on: !msg.fav })
                  }
                >
                  <Star aria-hidden className={msg.fav ? "fill-current" : ""} />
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
                  <X aria-hidden />
                </Button>
              </div>
              <IncomingText text={msg.text} selected={msg.id === copied} />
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
            </li>
          ))}
        </ul>
      )}
    </Panel>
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
  const notices = (copied || error !== null) && (
    <div className="flex w-full flex-col gap-1">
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
    </div>
  );

  return (
    <Panel
      id="images-heading"
      title={m.images}
      footer={notices}
      className="boxed:min-h-24"
    >
      <ul className="-my-3 flex flex-col divide-y divide-hairline">
        {items.map((img) => (
          <li key={img.id} className="flex items-start gap-1 py-3">
            <img
              alt={m.imageFrom(img.from)}
              src={previews[img.id]}
              className="mr-2 size-20 rounded-md bg-muted object-contain"
            />
            <div className="min-w-0 flex-1">
              <p className="text-xs text-muted-foreground">{img.from}</p>
              <p className="text-sm text-muted-foreground">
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
              <X aria-hidden />
            </Button>
          </li>
        ))}
      </ul>
    </Panel>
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
  const notices = (saved || error !== null) && (
    <div className="flex w-full flex-col gap-1">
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
    </div>
  );

  return (
    <Panel
      id="files-heading"
      title={m.files}
      footer={notices}
      className="boxed:max-h-[24%] boxed:shrink-0"
    >
      {items.length > 0 && (
        <ul className="-my-3 flex flex-col divide-y divide-hairline">
          {items.map((file) => (
            <li key={file.id} className="flex items-start gap-1 py-3">
              <div className="min-w-0 flex-1">
                <p className="text-xs text-muted-foreground">{file.from}</p>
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
                <X aria-hidden />
              </Button>
            </li>
          ))}
        </ul>
      )}
    </Panel>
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
    <Card>
      <CardContent className="gap-2.5">
        <Label className="cursor-pointer flex-row-reverse justify-between gap-4 font-semibold">
          <Switch
            aria-describedby="history-hint"
            checked={on}
            onCheckedChange={(next) => toggle(next)}
          />
          {m.keepHistory}
        </Label>
        <CardDescription id="history-hint">{m.keepHistoryHint}</CardDescription>
        <Label>
          {m.historyDays}
          <NativeSelect
            value={days}
            disabled={!on}
            onChange={(e) => choose(Number(e.target.value))}
          >
            <NativeSelectOption value={1}>{m.days1}</NativeSelectOption>
            <NativeSelectOption value={7}>{m.days7}</NativeSelectOption>
            <NativeSelectOption value={30}>{m.days30}</NativeSelectOption>
          </NativeSelect>
        </Label>
        {error !== null && (
          <p role="alert" className="text-sm text-destructive">
            {explain(m, { code: error, fallback: "historyFailed" })}
          </p>
        )}
      </CardContent>
    </Card>
  );
}
