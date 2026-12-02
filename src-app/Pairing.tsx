import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState } from "react";
import { Button } from "@/components/ui/button";

// Mirrors `pairing_session::Status` in the Rust core.
export type PairingStatus =
  | { state: "idle" | "waiting" | "connecting" | "confirming" }
  | { state: "code"; code: string; peer: string }
  | { state: "paired"; peer: string }
  | { state: "failed"; reason: string };

type PairedDevice = { id: string; name: string };

const POLL_MS = 300;

const INTERRUPTED = "การจับคู่ถูกขัดจังหวะ อาจมีการรบกวนในเครือข่าย";
const NOT_SAVED = "บันทึกอุปกรณ์ที่จับคู่ไม่ได้";

// Fixed English labels from Rust, shown in Thai.
const FAILURE_TEXT: Record<string, string> = {
  "pairing wait expired": "หมดเวลารออุปกรณ์ จับคู่ไม่สำเร็จ",
  "pairing protocol error": INTERRUPTED,
  "pairing connection failed": INTERRUPTED,
  "pairing timed out": "หมดเวลายืนยัน จับคู่ไม่สำเร็จ",
  "pairing rejected": "การจับคู่ถูกปฏิเสธ",
  "pairing port in use": "พอร์ต 47322 ถูกใช้อยู่ เปิดรอไม่ได้",
  "could not save the paired device": NOT_SAVED,
  "paired-device list unavailable": NOT_SAVED,
  "paired-device list is invalid": NOT_SAVED,
};

// Errors from the commands themselves, before or outside a pairing.
const COMMAND_TEXT: Record<string, string> = {
  "key store unavailable": "ใช้การจับคู่ไม่ได้: เข้าถึงที่เก็บกุญแจไม่ได้",
  "stored identity is corrupt": "ใช้การจับคู่ไม่ได้: กุญแจของเครื่องเสียหาย",
  "paired-device list unavailable": "ใช้การจับคู่ไม่ได้: เปิดรายการอุปกรณ์ที่จับคู่ไม่ได้",
  "paired-device list is invalid": "ใช้การจับคู่ไม่ได้: รายการอุปกรณ์ที่จับคู่เสียหาย",
  "pairing already running": "กำลังจับคู่อยู่",
  "pairing port in use": "พอร์ต 47322 ถูกใช้อยู่ เปิดรอไม่ได้",
  "invalid address": "ที่อยู่ IP ไม่ถูกต้อง",
  "device not paired": "อุปกรณ์นี้ไม่ได้จับคู่แล้ว",
};

const RUNNING = new Set(["waiting", "connecting", "code", "confirming"]);

/** Pairing state for the app; polls the core only while a pairing runs. */
export function usePairing() {
  const [status, setStatus] = useState<PairingStatus>({ state: "idle" });
  const [polling, setPolling] = useState(false);
  const [error, setError] = useState("");
  const [paired, setPaired] = useState<PairedDevice[]>([]);
  // Set when the identity or the paired list could not be loaded.
  const [unavailable, setUnavailable] = useState("");

  const refreshPaired = useCallback(
    () => invoke<PairedDevice[]>("list_paired").then(setPaired, () => {}),
    [],
  );

  useEffect(() => {
    invoke<PairedDevice[]>("list_paired").then(setPaired, (e) =>
      setUnavailable(COMMAND_TEXT[String(e)] ?? "ใช้การจับคู่ไม่ได้"),
    );
  }, []);

  useEffect(() => {
    if (!polling) return;
    // A failed poll keeps the last state; the next tick tries again.
    const timer = setInterval(() => {
      invoke<PairingStatus>("pairing_status").then(
        (s) => {
          setStatus(s);
          if (!RUNNING.has(s.state)) {
            setPolling(false);
            if (s.state === "paired") refreshPaired();
          }
        },
        () => {},
      );
    }, POLL_MS);
    return () => clearInterval(timer);
  }, [polling, refreshPaired]);

  async function call(cmd: string, args?: Record<string, unknown>) {
    try {
      await (args ? invoke(cmd, args) : invoke(cmd));
      setError("");
      return true;
    } catch (e) {
      setError(COMMAND_TEXT[String(e)] ?? "จับคู่ไม่สำเร็จ");
      return false;
    }
  }

  async function start(cmd: string, next: PairingStatus, args?: object) {
    if (await call(cmd, args as Record<string, unknown>)) {
      setStatus(next);
      setPolling(true);
    }
  }

  return {
    status,
    running: RUNNING.has(status.state),
    // Starting a pairing is off while one runs or when it cannot work.
    blocked: RUNNING.has(status.state) || unavailable !== "",
    unavailable,
    error,
    paired,
    wait: () => start("pairing_wait", { state: "waiting" }),
    connect: (addr: string) =>
      start("pairing_connect", { state: "connecting" }, { addr }),
    answer: (accept: boolean) => call("pairing_answer", { accept }),
    cancel: () => call("pairing_cancel"),
    revoke: async (id: string) => {
      await call("revoke_device", { id });
      await refreshPaired();
    },
  };
}

export type Pairing = ReturnType<typeof usePairing>;

/** Only IPv4 devices can be paired; IPv6 rows get no button. */
export function canPair(addr: string) {
  return !addr.startsWith("[");
}

export function PairingPanel({ pairing }: { pairing: Pairing }) {
  const { status } = pairing;
  return (
    <section aria-labelledby="pairing-heading" className="flex flex-col gap-2">
      <h2 id="pairing-heading" className="font-medium">
        จับคู่อุปกรณ์
      </h2>
      <div>
        <Button onClick={pairing.wait} disabled={pairing.blocked}>
          รออุปกรณ์
        </Button>
      </div>
      {(status.state === "waiting" || status.state === "connecting") && (
        <div className="flex items-center gap-2">
          <p>
            {status.state === "waiting" ? "กำลังรออุปกรณ์อีกเครื่อง" : "กำลังเชื่อมต่อ"}
          </p>
          <Button variant="outline" onClick={pairing.cancel}>
            ยกเลิก
          </Button>
        </div>
      )}
      {status.state === "code" && (
        <div className="flex flex-col gap-2">
          <output
            aria-label="รหัสจับคู่"
            className="font-mono text-4xl tracking-widest"
          >
            {status.code}
          </output>
          <p>{status.peer}</p>
          <p>ตรวจว่ารหัสตรงกับอีกเครื่อง</p>
          <div className="flex gap-2">
            <Button onClick={() => pairing.answer(true)}>ตรงกัน</Button>
            <Button variant="outline" onClick={() => pairing.answer(false)}>
              ไม่ตรง
            </Button>
          </div>
        </div>
      )}
      {status.state === "confirming" && <p>รออีกเครื่องยืนยัน</p>}
      {status.state === "paired" && (
        <p role="status">จับคู่กับ {status.peer} แล้ว</p>
      )}
      {status.state === "failed" &&
        (status.reason === "cancelled" ? (
          <p role="status">ยกเลิกแล้ว</p>
        ) : (
          <p role="alert" className="text-destructive">
            {FAILURE_TEXT[status.reason] ?? "จับคู่ไม่สำเร็จ"}
          </p>
        ))}
      {pairing.unavailable && (
        <p role="alert" className="text-destructive">
          {pairing.unavailable}
        </p>
      )}
      {pairing.error && (
        <p role="alert" className="text-destructive">
          {pairing.error}
        </p>
      )}
    </section>
  );
}

export function PairedList({
  pairing,
  online,
  canSend,
  onSend,
  paused,
  onPause,
}: {
  pairing: Pairing;
  /** Ids of devices found by mDNS; only those can be sent to. */
  online: Set<string>;
  canSend: boolean;
  onSend: (id: string) => void;
  /** Ids of devices auto sync skips in both directions. */
  paused: Set<string>;
  onPause: (id: string, paused: boolean) => void;
}) {
  return (
    <section aria-labelledby="paired-heading">
      <h2 id="paired-heading" className="font-medium">
        อุปกรณ์ที่จับคู่แล้ว
      </h2>
      {pairing.unavailable ? null : pairing.paired.length === 0 ? (
        <p className="text-muted-foreground">ยังไม่มีอุปกรณ์ที่จับคู่</p>
      ) : (
        <ul>
          {pairing.paired.map((d) => (
            <li key={d.id} className="flex items-center gap-2">
              <span className="flex-1">{d.name}</span>
              <Button
                aria-label={`ส่งไปยัง ${d.name}`}
                disabled={!canSend || !online.has(d.id)}
                onClick={() => onSend(d.id)}
              >
                ส่ง
              </Button>
              <Button
                variant="outline"
                aria-pressed={paused.has(d.id)}
                aria-label={`${paused.has(d.id) ? "ทำต่อ" : "หยุดชั่วคราว"} ${d.name}`}
                onClick={() => onPause(d.id, !paused.has(d.id))}
              >
                {paused.has(d.id) ? "ทำต่อ" : "หยุดชั่วคราว"}
              </Button>
              <Button
                variant="outline"
                aria-label={`ยกเลิกการจับคู่ ${d.name}`}
                onClick={() => pairing.revoke(d.id)}
              >
                ยกเลิกการจับคู่
              </Button>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
