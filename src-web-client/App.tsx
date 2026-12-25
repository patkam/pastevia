import { useEffect, useRef, useState } from "react";
import { Button } from "../src-app/components/ui/button";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "../src-app/components/ui/card";
import { Input } from "../src-app/components/ui/input";
import { Label } from "../src-app/components/ui/label";
import { Logo } from "../src-app/components/ui/logo";
import {
  NativeSelect,
  NativeSelectOption,
} from "../src-app/components/ui/native-select";
import { Textarea } from "../src-app/components/ui/textarea";
import { readClipboard, writeClipboard } from "./clipboard";
import { errorText, pickLang, strings } from "./i18n";
import { holdLock } from "./lock";
import { Relay } from "./relay";
import { openStore, type Pin, type Store } from "./store";
import { type ClientApi, loadWasm, type Wasm, type WebEvent } from "./wasm";

const MAX_TEXT_BYTES = 64 * 1024;

type Ctx = { wasm: Wasm; store: Store; identity: Uint8Array };
type Session = { client: ClientApi; relay: Relay };
type Item = { key: number; from: string; text: string; at: string };

function Received({ item, labels }: { item: Item; labels: typeof strings.en }) {
  const [state, setState] = useState<"idle" | "copied" | "manual">("idle");
  const manual = useRef<HTMLTextAreaElement>(null);
  useEffect(() => {
    if (state === "manual") manual.current?.select();
  }, [state]);
  return (
    <li className="flex flex-col gap-1.5">
      <span className="flex gap-2 text-xs text-muted-foreground">
        <span>{item.from}</span>
        <time>{item.at}</time>
      </span>
      <span className="break-words whitespace-pre-wrap">
        {state === "copied" ? (
          <mark className="rounded-xs bg-selection box-decoration-clone text-selection-foreground">
            {item.text}
          </mark>
        ) : (
          item.text
        )}
      </span>
      <Button
        variant="outline"
        className="self-start"
        onClick={async () =>
          setState((await writeClipboard(item.text)) ? "copied" : "manual")
        }
      >
        {labels.copy}
      </Button>
      {state === "copied" && <span>{labels.copied}</span>}
      {state === "manual" && (
        <>
          <Textarea ref={manual} readOnly value={item.text} />
          <span>{labels.pressCopy}</span>
        </>
      )}
    </li>
  );
}

export default function App() {
  const lang = pickLang(navigator.language);
  const t = strings[lang];
  useEffect(() => {
    document.documentElement.lang = lang;
  }, [lang]);
  const [phase, setPhase] = useState<
    "loading" | "busy" | "failed" | "ready" | "forgotten"
  >("loading");
  const ctx = useRef<Ctx | null>(null);
  const session = useRef<Session | null>(null);
  const seq = useRef(0);
  const box = useRef<HTMLTextAreaElement>(null);
  const [deviceId, setDeviceId] = useState("");
  const [pins, setPins] = useState<Pin[]>([]);
  const [connected, setConnected] = useState(false);
  const [items, setItems] = useState<Item[]>([]);
  const [code, setCode] = useState("");
  const [pairing, setPairing] = useState(false);
  const [pairNote, setPairNote] = useState("");
  const [target, setTarget] = useState("");
  const [draft, setDraft] = useState("");
  const [status, setStatus] = useState("");

  function start(c: Ctx, list: Pin[]) {
    const relay = new Relay(`${location.origin.replace(/^http/, "ws")}/v1/ws`);
    const onEvent = (e: WebEvent) => {
      if (session.current?.relay !== relay) return;
      if (e.type === "ready") {
        relay.ready();
        setConnected(true);
      } else if (e.type === "closed") {
        setConnected(false);
      } else {
        seq.current += 1;
        const at = new Date().toLocaleTimeString();
        const item = { key: seq.current, from: e.from, text: e.text, at };
        setItems((old) => [item, ...old]);
      }
    };
    const client = c.wasm.newClient(
      c.identity,
      JSON.stringify(list),
      location.origin,
      (b) => relay.send(b),
      onEvent,
    );
    relay.start(client);
    session.current = { client, relay };
  }

  // biome-ignore lint/correctness/useExhaustiveDependencies: runs once per page load
  useEffect(() => {
    holdLock(
      async () => {
        try {
          const store = await openStore();
          const wasm = await loadWasm();
          let identity = await store.identity();
          if (!identity) {
            identity = wasm.generateIdentity();
            await store.setIdentity(identity);
          }
          const list = await store.pins();
          ctx.current = { wasm, store, identity };
          setDeviceId(wasm.deviceId(identity));
          setPins(list);
          setPhase("ready");
          start(ctx.current, list);
        } catch {
          setPhase("failed");
        }
      },
      () => setPhase("busy"),
    );
    return () => session.current?.relay.stop();
  }, []);

  async function pair(c: Ctx, s: Session) {
    const hash = c.wasm.roomCodeHash(code);
    if (!hash) {
      setPairNote(errorText(t, "check the pairing code", "pairing failed"));
      return;
    }
    if (await c.store.codeUsed(hash)) {
      setPairNote(t.codeUsed);
      return;
    }
    await c.store.markCodeUsed(hash);
    setPairing(true);
    try {
      const peer = await s.client.pair(code, t.browserName);
      await c.store.addPin(peer);
      const list = [...pins.filter((p) => p.id !== peer.id), peer];
      setPins(list);
      setPairNote(t.paired(peer.name));
      s.relay.stop();
      start(c, list);
    } catch (e) {
      setPairNote(errorText(t, e, "pairing failed"));
    } finally {
      setCode("");
      setPairing(false);
    }
  }

  async function send(s: Session, to: string, text: string) {
    if (new TextEncoder().encode(text).length > MAX_TEXT_BYTES) {
      setStatus(t.tooLarge);
      return;
    }
    try {
      await s.client.send_text(to, text);
      setStatus(t.sent);
    } catch (e) {
      setStatus(errorText(t, e, "send failed"));
    }
  }

  async function forget(c: Ctx) {
    session.current?.relay.stop();
    session.current = null;
    try {
      await c.store.forget();
      setPhase("forgotten");
    } catch {
      setPhase("failed");
    }
  }

  if (phase === "failed") return <p className="p-4">{t.loadFailed}</p>;
  if (phase === "busy") return <p className="p-4">{t.secondTab}</p>;
  if (phase === "forgotten") return <p className="p-4">{t.forgotten}</p>;
  const c = ctx.current;
  const s = session.current;
  if (phase === "loading" || !c || !s)
    return <p className="p-4">{t.loading}</p>;
  const to = target || pins[0]?.id || "";

  return (
    <main className="mx-auto flex max-w-xl flex-col gap-3.5 px-3 py-4 sm:px-6">
      <header className="flex items-center gap-2.5 border-b pb-3">
        <Logo className="size-6" />
        <h1 className="flex-1 text-base font-semibold">{t.title}</h1>
        <span className="flex items-center gap-1.5 text-sm text-muted-foreground">
          <span
            aria-hidden
            className={`size-2 rounded-full ${connected ? "bg-online" : "bg-input"}`}
          />
          {connected ? t.connected : t.offline}
        </span>
      </header>

      {pins.length > 0 && (
        <>
          <Card>
            <CardContent>
              <Label className="gap-3">
                {t.sendTo}
                <NativeSelect
                  value={to}
                  onChange={(e) => setTarget(e.target.value)}
                  className="min-w-0 flex-1"
                >
                  {pins.map((p) => (
                    <NativeSelectOption key={p.id} value={p.id}>
                      {p.name}
                    </NativeSelectOption>
                  ))}
                </NativeSelect>
              </Label>
              <Button
                onClick={async () => {
                  const text = await readClipboard();
                  if (text === undefined) {
                    box.current?.focus();
                    setStatus(t.clipboardDenied);
                    return;
                  }
                  await send(s, to, text);
                }}
              >
                {t.pasteSend}
              </Button>
              <Textarea
                ref={box}
                aria-label={t.typeHere}
                placeholder={t.typeHere}
                value={draft}
                onChange={(e) => setDraft(e.target.value)}
                className="min-h-32"
              />
              <Button
                variant="outline"
                className="self-start"
                onClick={() => send(s, to, draft)}
              >
                {t.send}
              </Button>
              {status && <p role="status">{status}</p>}
            </CardContent>
          </Card>
          <Card>
            <CardHeader>
              <CardTitle>{t.received}</CardTitle>
            </CardHeader>
            <CardContent
              className="max-h-[60dvh] overflow-y-auto"
              tabIndex={0}
              role="region"
              aria-label={t.received}
            >
              <ul className="flex flex-col gap-4">
                {items.map((item) => (
                  <Received key={item.key} item={item} labels={t} />
                ))}
              </ul>
            </CardContent>
          </Card>
        </>
      )}

      <Card>
        <CardHeader>
          <CardTitle>{t.pairTitle}</CardTitle>
        </CardHeader>
        <CardContent>
          {pins.length === 0 && (
            <>
              <p>{t.yourId}</p>
              <code className="break-all">{deviceId}</code>
              <p>{t.allowHint}</p>
            </>
          )}
          <CardDescription>{t.pairHint}</CardDescription>
          <Label className="flex-col items-start gap-1">
            {t.pairingCode}
            <Input
              value={code}
              onChange={(e) => setCode(e.target.value)}
              autoComplete="off"
              spellCheck={false}
              autoCapitalize="off"
              autoCorrect="off"
              className="font-mono"
            />
          </Label>
          <Button
            disabled={pairing || !connected}
            variant="outline"
            className="self-start"
            onClick={() => pair(c, s)}
          >
            {t.pair}
          </Button>
          {pairNote && (
            <p role="alert" className="flex gap-2">
              <span>{pairNote}</span>
              <Button
                variant="link"
                size="sm"
                className="px-0"
                onClick={() => setPairNote("")}
              >
                {t.dismiss}
              </Button>
            </p>
          )}
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle>{t.devices}</CardTitle>
        </CardHeader>
        <CardContent>
          <ul>
            {pins.map((p) => (
              <li key={p.id}>{p.name}</li>
            ))}
          </ul>
          {pins.length > 0 && (
            <p className="text-sm text-muted-foreground">
              {t.yourId}: <code className="break-all">{deviceId}</code>
            </p>
          )}
          <CardDescription>{t.risk}</CardDescription>
          <Button
            variant="outline"
            className="self-start"
            onClick={() => forget(c)}
          >
            {t.forget}
          </Button>
        </CardContent>
      </Card>
    </main>
  );
}
