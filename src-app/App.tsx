import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import { IncomingList } from "./Incoming";
import { canPair, PairedList, PairingPanel, usePairing } from "./Pairing";

type Device = { id: string; addr: string; manual: boolean };

const POLL_MS = 2000;

// Rust returns fixed English labels; map them to UI text.
const ERROR_TEXT: Record<string, string> = {
  "clipboard has no text": "คลิปบอร์ดไม่มีข้อความ",
  "text exceeds 64 KiB": "ข้อความยาวเกิน 64 KiB",
  "invalid address": "ที่อยู่ IP ไม่ถูกต้อง",
  "device list full": "รายการอุปกรณ์เต็ม",
  "device offline": "อุปกรณ์ออฟไลน์หรือไม่พบในเครือข่าย",
  "no reply from device": "อุปกรณ์ไม่ตอบรับ ไม่แน่ใจว่าได้รับข้อความหรือไม่",
  "device not trusted": "อุปกรณ์ไม่น่าเชื่อถือ ไม่ได้ส่ง",
  "device not paired": "อุปกรณ์นี้ไม่ได้จับคู่แล้ว",
  "invalid device id": "รหัสอุปกรณ์ไม่ถูกต้อง",
  "send failed": "ส่งไม่สำเร็จ",
  "auto sync unavailable": "เปิด Auto Sync ไม่ได้",
  "invalid device name": "ชื่ออุปกรณ์ต้องยาว 1–64 ตัวอักษร",
  "settings not saved": "บันทึกการตั้งค่าไม่ได้",
};

type AutoSyncState = { on: boolean; paused: string[] };

function App() {
  const [text, setText] = useState("");
  const [status, setStatus] = useState("");
  const [error, setError] = useState("");
  const [devices, setDevices] = useState<Device[]>([]);
  const [addr, setAddr] = useState("");
  const [sending, setSending] = useState(false);
  const [autoOn, setAutoOn] = useState(false);
  const [paused, setPaused] = useState<Set<string>>(new Set());
  const [name, setName] = useState("");
  const pairing = usePairing();

  const loadName = useCallback(
    () => invoke<string>("device_name").then(setName, () => {}),
    [],
  );
  useEffect(() => {
    loadName();
  }, [loadName]);

  // Restored from saved settings on the Rust side; re-read on every poll so
  // changes made from the tray show here.
  const loadAuto = useCallback(
    () =>
      invoke<AutoSyncState>("auto_sync_state").then(
        (s) => {
          setAutoOn(s.on);
          setPaused(new Set(s.paused));
        },
        () => {},
      ),
    [],
  );

  // A failed refresh keeps the last list instead of blanking it.
  const refresh = useCallback(() => {
    loadAuto();
    return invoke<Device[]>("list_devices").then(setDevices, () => {});
  }, [loadAuto]);

  useEffect(() => {
    refresh();
    const timer = setInterval(refresh, POLL_MS);
    return () => clearInterval(timer);
  }, [refresh]);

  async function run(
    action: () => Promise<void>,
    done: string,
    fallback = "ใช้คลิปบอร์ดไม่ได้",
  ) {
    try {
      await action();
      setError("");
      setStatus(done);
    } catch (e) {
      setStatus("");
      setError(ERROR_TEXT[String(e)] ?? fallback);
    }
  }

  const online = new Set(devices.filter((d) => !d.manual).map((d) => d.id));
  // One send at a time: a wait can last 15 s, and a second press would
  // show the text twice on the receiver.
  async function send(id: string) {
    setSending(true);
    setError("");
    setStatus("กำลังส่ง…");
    await run(() => invoke("send_text", { id, text }), "ส่งแล้ว", "ส่งไม่สำเร็จ");
    setSending(false);
  }

  const toggleAuto = (on: boolean) =>
    run(
      async () => {
        await invoke("set_auto_sync", { on });
        setAutoOn(on);
      },
      on ? "เปิด Auto Sync แล้ว" : "ปิด Auto Sync แล้ว",
      "เปิด Auto Sync ไม่ได้",
    );
  const pause = (id: string, p: boolean) =>
    run(
      async () => {
        await invoke("set_paused", { id, paused: p });
        setPaused((prev) => {
          const next = new Set(prev);
          if (p) next.add(id);
          else next.delete(id);
          return next;
        });
      },
      p ? "หยุดชั่วคราวแล้ว" : "ทำต่อแล้ว",
      "ทำรายการไม่สำเร็จ",
    );

  const saveName = () =>
    run(
      async () => {
        await invoke("set_device_name", { name });
        await loadName();
      },
      "บันทึกชื่อแล้ว",
      "บันทึกการตั้งค่าไม่ได้",
    );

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

      <div className="flex gap-2">
        <label htmlFor="device-name" className="sr-only">
          ชื่ออุปกรณ์
        </label>
        <input
          id="device-name"
          className="flex-1 rounded-md border p-2"
          placeholder="ชื่ออุปกรณ์"
          value={name}
          onChange={(e) => setName(e.target.value)}
        />
        <Button onClick={saveName}>บันทึกชื่อ</Button>
      </div>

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
      <label className="flex items-center gap-2 font-medium">
        <input
          type="checkbox"
          checked={autoOn}
          onChange={(e) => toggleAuto(e.target.checked)}
        />
        Auto Sync
      </label>
      <PairedList
        pairing={pairing}
        online={online}
        canSend={text.trim() !== "" && !sending}
        onSend={send}
        paused={paused}
        onPause={pause}
      />
      <IncomingList />
    </main>
  );
}

export default App;
