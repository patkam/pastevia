import { invoke } from "@tauri-apps/api/core";
import { cn } from "cn";
import { type ReactNode, useCallback, useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import { CardDescription } from "@/components/ui/card";
import { Panel } from "@/components/ui/panel";
import { useFocusReturn } from "./focus";
import { explain, type Problem, useMessages } from "./i18n";

export type PairingStatus =
  | { state: "idle" | "waiting" | "connecting" | "confirming" }
  | { state: "web"; string: string }
  | { state: "code"; code: string; peer: string }
  | { state: "approve"; peer: string }
  | { state: "paired"; peer: string }
  | { state: "failed"; reason: string };

type PairedDevice = {
  id: string;
  name: string;
  kind?: "app" | "web";
  account?: boolean;
};

const POLL_MS = 300;

const RUNNING = new Set([
  "waiting",
  "connecting",
  "web",
  "code",
  "approve",
  "confirming",
]);

export type QrImage = { size: number; cells: boolean[] };

export function usePairing() {
  const [status, setStatus] = useState<PairingStatus>({ state: "idle" });
  const [polling, setPolling] = useState(false);
  const [error, setError] = useState<Problem | null>(null);
  const [paired, setPaired] = useState<PairedDevice[]>([]);
  const [unavailable, setUnavailable] = useState<Problem | null>(null);
  const [qr, setQr] = useState<QrImage | null>(null);
  const [web, setWeb] = useState(false);
  const waiting = status.state === "waiting";
  const holdPairing = useFocusReturn("pairing-heading");
  const holdPaired = useFocusReturn("paired-heading");

  useEffect(() => {
    if (!waiting) {
      setQr(null);
      return;
    }
    invoke<QrImage | null>("pairing_qr").then(setQr, () => setQr(null));
  }, [waiting]);

  const refreshPaired = useCallback(
    () => invoke<PairedDevice[]>("list_paired").then(setPaired, () => {}),
    [],
  );

  useEffect(() => {
    invoke<PairedDevice[]>("list_paired").then(setPaired, (e) =>
      setUnavailable({ code: String(e), fallback: "pairingUnavailable" }),
    );
  }, []);

  useEffect(() => {
    if (!polling) return;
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
      setError(null);
      return true;
    } catch (e) {
      setError({ code: String(e), fallback: "pairFailed" });
      return false;
    }
  }

  async function start(cmd: string, next: PairingStatus, args?: object) {
    holdPairing();
    if (await call(cmd, args as Record<string, unknown>)) {
      setWeb(cmd === "pairing_web");
      setStatus(next);
      setPolling(true);
    }
  }

  return {
    status,
    running: RUNNING.has(status.state),
    blocked: RUNNING.has(status.state) || unavailable !== null,
    unavailable,
    error,
    paired,
    qr,
    web,
    wait: () => start("pairing_wait", { state: "waiting" }),
    pairWeb: () => start("pairing_web", { state: "connecting" }),
    connect: (addr: string) =>
      start("pairing_connect", { state: "connecting" }, { addr }),
    answer: (accept: boolean) => {
      holdPairing();
      return call("pairing_answer", { accept });
    },
    cancel: () => {
      holdPairing();
      return call("pairing_cancel");
    },
    revoke: async (id: string) => {
      holdPaired();
      await call("revoke_device", { id });
      await refreshPaired();
    },
  };
}

export type Pairing = ReturnType<typeof usePairing>;

export function canPair(addr: string) {
  return !addr.startsWith("[");
}

function QrCode({ image }: { image: QrImage }) {
  const m = useMessages();
  const quiet = 4;
  const full = image.size + quiet * 2;
  return (
    <svg
      role="img"
      aria-label={m.qrLabel}
      viewBox={`0 0 ${full} ${full}`}
      className="size-48 rounded-md border"
      shapeRendering="crispEdges"
    >
      <rect width={full} height={full} fill="#fff" />
      {image.cells.map((dark, i) =>
        dark ? (
          <rect
            // biome-ignore lint/suspicious/noArrayIndexKey: cells are a fixed grid
            key={i}
            x={(i % image.size) + quiet}
            y={Math.floor(i / image.size) + quiet}
            width={1}
            height={1}
            fill="#000"
          />
        ) : null,
      )}
    </svg>
  );
}

function CodeSlot({ code }: { code: string }) {
  const m = useMessages();
  const half = Math.ceil(code.length / 2);
  return (
    <output
      aria-label={m.code}
      className="inline-flex gap-4 self-start rounded-xs bg-selection px-3 py-1 text-6xl leading-tight font-medium tabular-nums text-selection-foreground"
    >
      <span>{code.slice(0, half)}</span>
      <span>{code.slice(half)}</span>
    </output>
  );
}

export function PairingPanel({
  pairing,
  offerAuto,
  webPairing,
  relayOn,
}: {
  pairing: Pairing;
  offerAuto?: () => void;
  webPairing: boolean;
  relayOn: boolean;
}) {
  const { status } = pairing;
  const m = useMessages();
  return (
    <Panel
      id="pairing-heading"
      title={m.pairing}
      actions={
        <>
          {webPairing && (
            <Button
              size="sm"
              variant="outline"
              onClick={pairing.pairWeb}
              disabled={pairing.blocked || !relayOn}
            >
              {m.pairWeb}
            </Button>
          )}
          <Button size="sm" onClick={pairing.wait} disabled={pairing.blocked}>
            {m.wait}
          </Button>
        </>
      }
      className="boxed:max-h-[70%] boxed:shrink-0"
    >
      {status.state === "idle" && !pairing.unavailable && !pairing.error && (
        <p className="text-sm text-muted-foreground">{m.pairHint}</p>
      )}
      {(status.state === "waiting" || status.state === "connecting") && (
        <div className="flex items-center gap-3 text-sm">
          <span
            aria-hidden
            className="size-2 motion-safe:animate-pulse rounded-full bg-primary"
          />
          <p className="flex-1">
            {status.state === "waiting" ? m.waiting : m.connecting}
          </p>
          <Button variant="outline" size="sm" onClick={pairing.cancel}>
            {m.cancel}
          </Button>
        </div>
      )}
      {status.state === "web" && (
        <div className="flex flex-col gap-3">
          <output
            aria-label={m.pairingString}
            className="self-start rounded-xs bg-selection px-2 py-1 font-mono text-2xl font-medium break-all text-selection-foreground"
          >
            {status.string}
          </output>
          <div className="flex items-center gap-3 text-sm">
            <p className="flex-1 text-muted-foreground">{m.pairWebHint}</p>
            <Button variant="outline" size="sm" onClick={pairing.cancel}>
              {m.cancel}
            </Button>
          </div>
        </div>
      )}
      {status.state === "code" && (
        <div className="flex flex-col gap-3">
          <CodeSlot code={status.code} />
          <div className="text-sm">
            <p className="font-medium">{status.peer}</p>
            <p className="text-muted-foreground">{m.checkCode}</p>
            <p className="text-muted-foreground">{m.codeOnlyIfShown}</p>
          </div>
          <div className="flex gap-2">
            <Button onClick={() => pairing.answer(true)}>{m.match}</Button>
            <Button variant="outline" onClick={() => pairing.answer(false)}>
              {m.noMatch}
            </Button>
          </div>
        </div>
      )}
      {status.state === "waiting" && pairing.qr && (
        <div className="flex flex-wrap items-center gap-4">
          <QrCode image={pairing.qr} />
          <CardDescription className="flex-1 basis-32">
            {m.qrHint}
          </CardDescription>
        </div>
      )}
      {status.state === "approve" && (
        <div className="flex flex-col gap-3">
          <p className="text-sm font-medium">{m.approveAsk(status.peer)}</p>
          <div className="flex gap-2">
            <Button onClick={() => pairing.answer(true)}>{m.allow}</Button>
            <Button variant="outline" onClick={() => pairing.answer(false)}>
              {m.deny}
            </Button>
          </div>
        </div>
      )}
      {status.state === "confirming" && (
        <p className="text-sm">{m.confirming}</p>
      )}
      {status.state === "paired" && (
        <div className="flex flex-col items-start gap-2">
          <p role="status" className="text-sm">
            {m.pairedWith(status.peer)}
          </p>
          {offerAuto && !pairing.web && (
            <Button size="sm" onClick={offerAuto}>
              {m.turnOnAuto}
            </Button>
          )}
        </div>
      )}
      {status.state === "failed" &&
        (status.reason === "cancelled" ? (
          <p role="status" className="text-sm">
            {m.cancelled}
          </p>
        ) : (
          <p role="alert" className="text-sm text-destructive">
            {m.pairFailures[status.reason] ?? m.pairFailed}
          </p>
        ))}
      {pairing.unavailable && (
        <p role="alert" className="text-sm text-destructive">
          {explain(m, pairing.unavailable, m.pairErrors)}
        </p>
      )}
      {pairing.error && (
        <p role="alert" className="text-sm text-destructive">
          {explain(m, pairing.error, m.pairErrors)}
        </p>
      )}
    </Panel>
  );
}

function PairedRows({
  pairing,
  online,
  viaManual,
  viaRelay,
  paused,
  action,
  empty,
  className,
  buttons,
}: {
  pairing: Pairing;
  online: Set<string>;
  viaManual: boolean;
  viaRelay: boolean;
  paused: Set<string>;
  action?: ReactNode;
  empty?: ReactNode;
  className?: string;
  buttons: (d: PairedDevice, isOnline: boolean, isPaused: boolean) => ReactNode;
}) {
  const m = useMessages();
  return (
    <Panel
      id="paired-heading"
      title={m.paired}
      actions={action}
      className={className}
    >
      {pairing.unavailable ? null : pairing.paired.length === 0 ? (
        <div className="flex flex-wrap items-center gap-3 text-sm text-muted-foreground">
          <p>{m.noPaired}</p>
          {empty}
        </div>
      ) : (
        <ul className="-my-2.5 flex flex-col divide-y divide-hairline">
          {pairing.paired.map((d) => {
            const isOnline = online.has(d.id);
            const isPaused = paused.has(d.id);
            const byAddress = viaManual && d.kind !== "web";
            return (
              <li
                key={d.id}
                className="flex flex-wrap items-center gap-x-1 gap-y-1.5 py-2.5"
              >
                <span
                  aria-hidden
                  className={cn(
                    "mr-2 size-2 shrink-0 rounded-full",
                    isOnline ? "bg-online" : "border border-muted-foreground",
                  )}
                />
                <div className="flex min-w-32 flex-1 flex-col leading-snug">
                  <span className="truncate font-medium">{d.name}</span>
                  <span className="flex flex-wrap gap-x-2 text-xs text-muted-foreground">
                    <span>
                      {isPaused
                        ? m.isPaused
                        : isOnline
                          ? m.online
                          : byAddress
                            ? m.viaManual
                            : viaRelay
                              ? m.viaRelay
                              : m.offline}
                    </span>
                    {d.kind === "web" && <span>{m.webKind}</span>}
                  </span>
                </div>
                <div className="ml-auto flex flex-wrap gap-1">
                  {buttons(d, isOnline || byAddress || viaRelay, isPaused)}
                </div>
              </li>
            );
          })}
        </ul>
      )}
    </Panel>
  );
}

export function PairedList({
  pairing,
  online,
  viaManual,
  viaRelay,
  paused,
  canSend,
  onSend,
  canSendImage,
  onSendImage,
  onSendRich,
  onSendFile,
  action,
  empty,
}: {
  pairing: Pairing;
  online: Set<string>;
  viaManual: boolean;
  viaRelay: boolean;
  paused: Set<string>;
  canSend: boolean;
  onSend: (id: string) => void;
  canSendImage: boolean;
  onSendImage: (id: string) => void;
  onSendRich?: (id: string) => void;
  onSendFile?: (id: string) => void;
  action?: ReactNode;
  empty?: ReactNode;
}) {
  const m = useMessages();
  return (
    <PairedRows
      pairing={pairing}
      online={online}
      viaManual={viaManual}
      viaRelay={viaRelay}
      paused={paused}
      action={action}
      empty={empty}
      className="boxed:max-h-[50%] boxed:shrink-0"
      buttons={(d, reachable) => (
        <>
          <Button
            variant="outline"
            size="sm"
            aria-label={m.sendImageTo(d.name)}
            disabled={!canSendImage || !reachable || d.kind === "web"}
            onClick={() => onSendImage(d.id)}
          >
            {m.sendImage}
          </Button>
          {onSendRich && (
            <Button
              variant="outline"
              size="sm"
              aria-label={m.sendRichTo(d.name)}
              disabled={!canSendImage || !reachable || d.kind === "web"}
              onClick={() => onSendRich(d.id)}
            >
              {m.sendRich}
            </Button>
          )}
          {onSendFile && (
            <Button
              variant="outline"
              size="sm"
              aria-label={m.sendFileTo(d.name)}
              disabled={!canSendImage || !reachable || d.kind === "web"}
              onClick={() => onSendFile(d.id)}
            >
              {m.sendFile}
            </Button>
          )}
          <Button
            size="sm"
            aria-label={m.sendTo(d.name)}
            disabled={!canSend || !reachable}
            onClick={() => onSend(d.id)}
          >
            {m.send}
          </Button>
        </>
      )}
    />
  );
}

export function PairedManager({
  pairing,
  online,
  viaManual,
  viaRelay,
  paused,
  onPause,
}: {
  pairing: Pairing;
  online: Set<string>;
  viaManual: boolean;
  viaRelay: boolean;
  paused: Set<string>;
  onPause: (id: string, paused: boolean) => void;
}) {
  const m = useMessages();
  return (
    <PairedRows
      pairing={pairing}
      online={online}
      viaManual={viaManual}
      viaRelay={viaRelay}
      paused={paused}
      className="boxed:flex-1"
      buttons={(d, _reachable, isPaused) => (
        <>
          <Button
            variant="ghost"
            size="sm"
            aria-pressed={isPaused}
            aria-label={`${isPaused ? m.resume : m.pause} ${d.name}`}
            onClick={() => onPause(d.id, !isPaused)}
          >
            {isPaused ? m.resume : m.pause}
          </Button>
          {d.account ? (
            <span className="px-2 text-xs text-muted-foreground">
              {m.inAccount}
            </span>
          ) : (
            <Button
              variant="ghost"
              size="sm"
              className="hover:text-destructive"
              aria-label={`${m.revoke} ${d.name}`}
              onClick={() => pairing.revoke(d.id)}
            >
              {m.revoke}
            </Button>
          )}
        </>
      )}
    />
  );
}
