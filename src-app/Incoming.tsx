import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { Button } from "@/components/ui/button";

// Mirrors `sync::Incoming` in the Rust core.
type Incoming = { id: number; from: string; text: string };

const POLL_MS = 2000;

/** Texts other devices sent; copying is always the user's choice. */
export function IncomingList() {
  const [items, setItems] = useState<Incoming[]>([]);
  const [unavailable, setUnavailable] = useState(false);
  const [status, setStatus] = useState("");
  const [error, setError] = useState("");

  useEffect(() => {
    // A failed poll keeps the last list; the next tick tries again.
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
      setError("");
      setStatus("คัดลอกแล้ว");
    } catch {
      setStatus("");
      setError("ใช้คลิปบอร์ดไม่ได้");
    }
  }

  return (
    <section aria-labelledby="incoming-heading" className="flex flex-col gap-2">
      <h2 id="incoming-heading" className="font-medium">
        ข้อความเข้า
      </h2>
      {items.length === 0 ? (
        <p className="text-muted-foreground">ยังไม่มีข้อความเข้า</p>
      ) : (
        <ul className="flex flex-col gap-2">
          {items.map((m) => (
            <li key={m.id} className="flex items-start gap-2">
              <div className="flex-1">
                <p className="text-muted-foreground">{m.from}</p>
                <p className="whitespace-pre-wrap break-words">{m.text}</p>
              </div>
              <Button
                variant="outline"
                aria-label={`คัดลอกข้อความจาก ${m.from}`}
                onClick={() => copy(m.text)}
              >
                คัดลอก
              </Button>
            </li>
          ))}
        </ul>
      )}
      {status && <p role="status">{status}</p>}
      {unavailable && (
        <p role="alert" className="text-destructive">
          รับข้อความเข้าไม่ได้
        </p>
      )}
      {error && (
        <p role="alert" className="text-destructive">
          {error}
        </p>
      )}
    </section>
  );
}
