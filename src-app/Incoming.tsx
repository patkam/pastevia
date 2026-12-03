import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import { useMessages } from "./i18n";

type Incoming = { id: number; from: string; text: string };

const POLL_MS = 2000;

export function IncomingList() {
  const m = useMessages();
  const [items, setItems] = useState<Incoming[]>([]);
  const [unavailable, setUnavailable] = useState(false);
  const [copied, setCopied] = useState(false);
  const [failed, setFailed] = useState(false);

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

  return (
    <section aria-labelledby="incoming-heading" className="flex flex-col gap-2">
      <h2 id="incoming-heading">{m.incoming}</h2>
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
      {failed && (
        <p role="alert" className="text-sm text-destructive">
          {m.clipboardUnavailable}
        </p>
      )}
    </section>
  );
}
