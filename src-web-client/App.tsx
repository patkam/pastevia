import { useEffect, useRef, useState } from "react";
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
    <li className="flex flex-col gap-1 border-b py-2">
      <span className="text-sm text-gray-500">
        {item.from} · {item.at}
      </span>
      <span className="whitespace-pre-wrap">{item.text}</span>
      <button
        type="button"
        className="self-start rounded border px-2"
        onClick={async () =>
          setState((await writeClipboard(item.text)) ? "copied" : "manual")
        }
      >
        {labels.copy}
      </button>
      {state === "copied" && <span>{labels.copied}</span>}
      {state === "manual" && (
        <>
          <textarea
            ref={manual}
            readOnly
            value={item.text}
            className="border"
          />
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
    <main className="mx-auto flex max-w-xl flex-col gap-6 p-4">
      <header className="flex items-baseline justify-between">
        <h1 className="text-xl font-semibold">{t.title}</h1>
        <span className="text-sm">{connected ? t.connected : t.offline}</span>
      </header>

      {pins.length > 0 && (
        <section className="flex flex-col gap-2">
          <label className="flex gap-2">
            {t.sendTo}
            <select
              value={to}
              onChange={(e) => setTarget(e.target.value)}
              className="border"
            >
              {pins.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.name}
                </option>
              ))}
            </select>
          </label>
          <button
            type="button"
            className="rounded border px-3 py-1"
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
          </button>
          <textarea
            ref={box}
            aria-label={t.typeHere}
            placeholder={t.typeHere}
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
            className="min-h-24 border p-2"
          />
          <button
            type="button"
            className="self-start rounded border px-3 py-1"
            onClick={() => send(s, to, draft)}
          >
            {t.send}
          </button>
          {status && <p role="status">{status}</p>}
          <h2 className="font-semibold">{t.received}</h2>
          <ul>
            {items.map((item) => (
              <Received key={item.key} item={item} labels={t} />
            ))}
          </ul>
        </section>
      )}

      <section className="flex flex-col gap-2">
        <h2 className="font-semibold">{t.pairTitle}</h2>
        {pins.length === 0 && (
          <>
            <p>{t.yourId}</p>
            <code className="break-all">{deviceId}</code>
            <p>{t.allowHint}</p>
          </>
        )}
        <p className="text-sm">{t.pairHint}</p>
        <label className="flex flex-col gap-1">
          {t.pairingCode}
          <input
            value={code}
            onChange={(e) => setCode(e.target.value)}
            autoComplete="off"
            spellCheck={false}
            autoCapitalize="off"
            autoCorrect="off"
            className="border p-1 font-mono"
          />
        </label>
        <button
          type="button"
          disabled={pairing || !connected}
          className="self-start rounded border px-3 py-1"
          onClick={() => pair(c, s)}
        >
          {t.pair}
        </button>
        {pairNote && (
          <p role="alert" className="flex gap-2">
            <span>{pairNote}</span>
            <button
              type="button"
              className="underline"
              onClick={() => setPairNote("")}
            >
              {t.dismiss}
            </button>
          </p>
        )}
      </section>

      <section className="flex flex-col gap-2">
        <h2 className="font-semibold">{t.devices}</h2>
        <ul>
          {pins.map((p) => (
            <li key={p.id}>{p.name}</li>
          ))}
        </ul>
        {pins.length > 0 && (
          <p className="text-sm">
            {t.yourId}: <code className="break-all">{deviceId}</code>
          </p>
        )}
        <p className="text-sm">{t.risk}</p>
        <button
          type="button"
          className="self-start rounded border px-3 py-1"
          onClick={() => forget(c)}
        >
          {t.forget}
        </button>
      </section>
    </main>
  );
}
