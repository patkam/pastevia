import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import { canPair, PairedList, PairingPanel, usePairing } from "./Pairing";

type Device = { id: string; addr: string; manual: boolean };

const POLL_MS = 2000;

// Rust returns fixed English labels; map them to UI text.
const ERROR_TEXT: Record<string, string> = {
  "clipboard has no text": "คลิปบอร์ดไม่มีข้อความ",
  "text exceeds 64 KiB": "ข้อความยาวเกิน 64 KiB",
  "invalid address": "ที่อยู่ IP ไม่ถูกต้อง",
  "device list full": "รายการอุปกรณ์เต็ม",
};

function App() {
  const [text, setText] = useState("");
  const [status, setStatus] = useState("");
  const [error, setError] = useState("");
  const [devices, setDevices] = useState<Device[]>([]);
  const [addr, setAddr] = useState("");
  const pairing = usePairing();

  // A failed refresh keeps the last list instead of blanking it.
  const refresh = useCallback(
    () => invoke<Device[]>("list_devices").then(setDevices, () => {}),
    [],
  );

  useEffect(() => {
    refresh();
    const timer = setInterval(refresh, POLL_MS);
    return () => clearInterval(timer);
  }, [refresh]);

  async function run(action: () => Promise<void>, done: string) {
    try {
      await action();
      setError("");
      setStatus(done);
    } catch (e) {
      setStatus("");
      setError(ERROR_TEXT[String(e)] ?? "ใช้คลิปบอร์ดไม่ได้");
    }
  }

  const paste = () =>
    run(async () => setText(await invoke<string>("read_clipboard")), "วางแล้ว");
  const copy = () => run(() => invoke("write_clipboard", { text }), "คัดลอกแล้ว");
  const add = () =>
    run(async () => {
      await invoke("add_device", { addr });
      setAddr("");
      await refresh();
    }, "เพิ่มอุปกรณ์แล้ว");

  return (
    <main className="mx-auto flex min-h-screen max-w-xl flex-col gap-6 p-8">
      <h1 className="text-3xl font-semibold">Pastevia</h1>

      <section aria-labelledby="devices-heading">
        <h2 id="devices-heading" className="font-medium">
          อุปกรณ์
        </h2>
        {devices.length === 0 ? (
          <p className="text-muted-foreground">ยังไม่พบอุปกรณ์</p>
        ) : (
          <ul className="text-muted-foreground">
            {devices.map((d) => (
              <li key={d.id} className="flex items-center gap-2">
                <span>{d.manual ? "กรอกเอง" : d.id.slice(0, 8)}</span>
                <span className="flex-1">{d.addr}</span>
                {canPair(d.addr) && (
                  <Button
                    variant="outline"
                    aria-label={`จับคู่ ${d.addr}`}
                    disabled={pairing.blocked}
                    onClick={() => pairing.connect(d.addr)}
                  >
                    จับคู่
                  </Button>
                )}
              </li>
            ))}
          </ul>
        )}
        <div className="mt-2 flex gap-2">
          <label htmlFor="device-addr" className="sr-only">
            IP:พอร์ต
          </label>
          <input
            id="device-addr"
            className="flex-1 rounded-md border p-2"
            placeholder="IP:พอร์ต"
            value={addr}
            onChange={(e) => setAddr(e.target.value)}
          />
          <Button onClick={add} disabled={!addr.trim()}>
            เพิ่ม
          </Button>
        </div>
      </section>

      <div className="flex flex-col gap-2">
        <label htmlFor="clip-text" className="font-medium">
          ข้อความ
        </label>
        <textarea
          id="clip-text"
          className="min-h-40 rounded-md border p-2"
          value={text}
          onChange={(e) => setText(e.target.value)}
        />
        {!text.trim() && <p className="text-muted-foreground">ยังไม่มีข้อความ</p>}
      </div>

      <div className="flex gap-2">
        <Button onClick={paste}>วางจากคลิปบอร์ด</Button>
        <Button onClick={copy} disabled={!text.trim()}>
          คัดลอก
        </Button>
      </div>

      {status && <p role="status">{status}</p>}
      {error && (
        <p role="alert" className="text-destructive">
          {error}
        </p>
      )}

      <PairingPanel pairing={pairing} />
      <PairedList pairing={pairing} />
    </main>
  );
}

export default App;
