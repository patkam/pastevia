import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import { explain, useMessages } from "./i18n";

type Incoming = { id: number; from: string; text: string };

const POLL_MS = 2000;

export function IncomingList() {
  const m = useMessages();
  const [items, setItems] = useState<Incoming[]>([]);
  const [unavailable, setUnavailable] = useState(false);
  const [copied, setCopied] = useState(false);
  const [failed, setFailed] = useState(false);
  const [clearFailed, setClearFailed] = useState(false);

  useEffect(() => {
    const refresh = () =>
      invoke<Incoming[]>("list_incoming").then(
        (list) => {
          setItems(list);
          setUnavailable(false);
        },
        () => setUnavailable(true),
      );
    refresh();
    const timer = setInterval(refresh, POLL_MS);
    return () => clearInterval(timer);
  }, []);

  async function copy(text: string) {
    try {
      await invoke("write_clipboard", { text });
      setFailed(false);
      setCopied(true);
    } catch {
      setCopied(false);
      setFailed(true);
    }
  }

  async function clear() {
    try {
      await invoke("clear_incoming");
      setItems([]);
      setCopied(false);
      setClearFailed(false);
    } catch {
      setClearFailed(true);
    }
  }

  return (
    <section aria-labelledby="incoming-heading" className="flex flex-col gap-2">
      <div className="flex items-center gap-2">
        <h2 id="incoming-heading" className="flex-1">
          {m.incoming}
        </h2>
        {items.length > 0 && (
          <Button variant="ghost" size="sm" onClick={clear}>
            {m.clearIncoming}
          </Button>
        )}
      </div>
      {items.length === 0 ? (
        <p className="text-sm text-muted-foreground">{m.noIncoming}</p>
      ) : (
        <ul className="flex flex-col border-t">
          {items.map((msg) => (
            <li key={msg.id} className="flex items-start gap-2 border-b py-3">
              <div className="min-w-0 flex-1">
                <p className="text-xs font-medium text-muted-foreground">
                  {msg.from}
                </p>
                <p className="line-clamp-6 whitespace-pre-wrap break-words">
                  {msg.text}
                </p>
              </div>
              <Button
                variant="outline"
                size="sm"
                aria-label={m.copyFrom(msg.from)}
                onClick={() => copy(msg.text)}
              >
                {m.copy}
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
      {failed && (
        <p role="alert" className="text-sm text-destructive">
          {m.clipboardUnavailable}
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
