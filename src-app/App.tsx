import { invoke } from "@tauri-apps/api/core";
import { Settings } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { FileList, HistorySetting, ImageList, IncomingList } from "./Incoming";
import {
  explain,
  type Key,
  LANG_NAMES,
  type Lang,
  MESSAGES,
  MessagesContext,
  type Problem,
  systemLang,
} from "./i18n";
import {
  canPair,
  PairedList,
  PairedManager,
  PairingPanel,
  usePairing,
} from "./Pairing";
import { RelaySetting } from "./RelaySetting";
import { THEMES, useTheme } from "./theme";

type Device = { id: string; addr: string; manual: boolean };

const POLL_MS = 2000;

type AutoSyncState = { on: boolean; paused: string[] };

type View = "send" | "devices" | "settings";

function App({ autoSend = __AUTO_SEND__ }: { autoSend?: boolean }) {
  const [lang, setLang] = useState<Lang>(() => systemLang(navigator.language));
  const m = MESSAGES[lang];
  const [text, setText] = useState("");
  const textBox = useRef<HTMLTextAreaElement>(null);
  const [status, setStatus] = useState<Key | "">("");
  const [error, setError] = useState<Problem | null>(null);
  const [devices, setDevices] = useState<Device[]>([]);
  const [addr, setAddr] = useState("");
  const [sending, setSending] = useState(false);
  const [autoOn, setAutoOn] = useState(false);
  const [paused, setPaused] = useState<Set<string>>(new Set());
  const [name, setName] = useState("");
  const [view, setView] = useState<View>("send");
  const [shared, setShared] = useState(false);
  const [relayOn, setRelayOn] = useState(false);
  const [theme, setTheme] = useTheme();
  const pairing = usePairing();

  useEffect(() => {
    invoke<string>("language").then(
      (l) => {
        if (l === "th" || l === "en") setLang(l);
      },
      () => {},
    );
  }, []);

  useEffect(() => {
    document.documentElement.lang = lang;
  }, [lang]);

  useEffect(() => {
    invoke<unknown>("relay_config").then(
      (r) => setRelayOn(r != null),
      () => {},
    );
  }, []);

  const loadName = useCallback(
    () => invoke<string>("device_name").then(setName, () => {}),
    [],
  );
  useEffect(() => {
    loadName();
  }, [loadName]);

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

  const refresh = useCallback(() => {
    loadAuto();
    invoke<string>("take_shared").then(
      (t) => {
        if (!t) return;
        setText(t);
        setView("send");
        setShared(true);
        setError(null);
        setStatus("shared");
      },
      (e) => {
        if (String(e) !== "text exceeds 64 KiB") return;
        setView("send");
        setStatus("");
        setError({ code: String(e), fallback: "sendFailed" });
      },
    );
    return invoke<Device[]>("list_devices").then(setDevices, () => {});
  }, [loadAuto]);

  useEffect(() => {
    refresh();
    const timer = setInterval(refresh, POLL_MS);
    return () => clearInterval(timer);
  }, [refresh]);

  useEffect(() => {
    if (!autoOn || !autoSend) return;
    const sync = () => {
      if (document.visibilityState === "hidden") return;
      invoke("sync_clipboard_now").catch(() => {});
    };
    sync();
    document.addEventListener("visibilitychange", sync);
    return () => document.removeEventListener("visibilitychange", sync);
  }, [autoOn, autoSend]);

  async function run(
    action: () => Promise<void>,
    done: Key,
    fallback: Key = "clipboardUnavailable",
  ) {
    try {
      await action();
      setError(null);
      setStatus(done);
    } catch (e) {
      setStatus("");
      setError({ code: String(e), fallback });
    }
  }

  const online = new Set(devices.filter((d) => !d.manual).map((d) => d.id));
  const viaManual = devices.some((d) => d.manual);
  async function deliver(action: () => Promise<void>) {
    setSending(true);
    setError(null);
    setStatus("sending");
    await run(action, "sent", "sendFailed");
    setSending(false);
  }

  const send = (id: string) =>
    deliver(async () => {
      await invoke("send_text", { id, text });
      setShared(false);
    });

  const sendImage = (id: string) =>
    deliver(async () => {
      await invoke("send_image", { id });
    });

  const sendFile = (id: string) =>
    deliver(async () => {
      await invoke("send_file", { id });
    });

  const sendRich = async (id: string) => {
    let kept = true;
    await deliver(async () => {
      kept = await invoke<boolean>("send_rich", { id });
    });
    if (!kept) setStatus("sentPlain");
  };

  const toggleAuto = (on: boolean) =>
    run(
      async () => {
        await invoke("set_auto_sync", { on });
        setAutoOn(on);
      },
      on ? "autoOn" : "autoOff",
      "autoUnavailable",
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
      p ? "pausedDone" : "resumed",
      "actionFailed",
    );

  const saveName = () =>
    run(
      async () => {
        await invoke("set_device_name", { name });
        await loadName();
      },
      "nameSaved",
      "settingsNotSaved",
    );

  const chooseLang = async (next: Lang) => {
    try {
      await invoke("set_language", { lang: next });
      setLang(next);
      setError(null);
    } catch (e) {
      setStatus("");
      setError({ code: String(e), fallback: "settingsNotSaved" });
    }
  };

  const paste = () =>
    run(async () => {
      try {
        setText(await invoke<string>("read_clipboard"));
      } catch (e) {
        if (String(e) === "clipboard unavailable: denied") {
          textBox.current?.focus();
        }
        throw e;
      }
    }, "pasted");
  const cancelShare = () => {
    setText("");
    setShared(false);
    setError(null);
    setStatus("shareCancelled");
  };
  const copy = () => run(() => invoke("write_clipboard", { text }), "copied");
  const add = () =>
    run(async () => {
      await invoke("add_device", { addr });
      setAddr("");
      await refresh();
    }, "deviceAdded");
  const removeAddr = (addr: string) =>
    run(async () => {
      await invoke("remove_device", { addr });
      await refresh();
    }, "deviceRemoved");

  const tab = (v: View, label: string) => (
    <Button
      variant="ghost"
      aria-current={view === v ? "page" : undefined}
      className="relative rounded-none border-b-2 border-transparent px-3 pointer-coarse:h-12 aria-[current=page]:border-b-primary aria-[current=page]:text-foreground"
      onClick={() => setView(v)}
    >
      {label}
      {v === "devices" && pairing.running && view !== "devices" && (
        <>
          <span
            aria-hidden
            className="size-1.5 rounded-full bg-primary motion-safe:animate-pulse"
          />
          <span className="sr-only">{m.pairingNow}</span>
        </>
      )}
    </Button>
  );

  const feedback = (
    <>
      {status && <p role="status">{m[status]}</p>}
      {error && (
        <p role="alert" className="text-destructive">
          {explain(m, error)}
        </p>
      )}
    </>
  );

  return (
    <MessagesContext.Provider value={m}>
      <main className="mx-auto flex min-h-screen max-w-5xl flex-col">
        <header className="flex items-end gap-3 border-b bg-card px-4 pt-2 sm:gap-6 sm:px-6">
          <h1
            tabIndex={-1}
            className="pb-2.5 text-lg font-semibold tracking-tight"
          >
            Pastevia
          </h1>
          <nav aria-label={m.views} className="flex flex-1 items-end">
            {tab("send", m.tabSend)}
            {tab("devices", m.tabDevices)}
            <Button
              variant="ghost"
              size="icon"
              aria-label={m.settings}
              aria-current={view === "settings" ? "page" : undefined}
              className="mb-1 ml-auto text-muted-foreground pointer-coarse:mb-0 pointer-coarse:size-12 aria-[current=page]:bg-muted aria-[current=page]:text-foreground"
              onClick={() => setView("settings")}
            >
              <Settings aria-hidden />
            </Button>
          </nav>
        </header>

        {view === "send" && (
          <div className="grid flex-1 grid-cols-1 content-start md:grid-cols-[minmax(0,3fr)_minmax(0,2fr)] md:content-stretch">
            <div className="flex flex-col gap-6 bg-card p-6 md:border-r">
              <div className="flex flex-col gap-2">
                <label htmlFor="clip-text" className="text-sm font-semibold">
                  {m.text}
                </label>
                <textarea
                  ref={textBox}
                  id="clip-text"
                  className="min-h-44 resize-y leading-relaxed"
                  value={text}
                  onChange={(e) => setText(e.target.value)}
                />
                <div className="flex flex-wrap items-center gap-2">
                  <Button onClick={paste}>{m.paste}</Button>
                  <Button
                    variant="outline"
                    onClick={copy}
                    disabled={!text.trim()}
                  >
                    {m.copy}
                  </Button>
                  {shared && (
                    <Button variant="outline" onClick={cancelShare}>
                      {m.cancelShare}
                    </Button>
                  )}
                  <div className="ml-auto text-sm">
                    {feedback}
                    {!text.trim() && !status && !error && (
                      <p className="text-muted-foreground">{m.noText}</p>
                    )}
                  </div>
                </div>
              </div>

              <PairedList
                pairing={pairing}
                online={online}
                viaManual={viaManual}
                viaRelay={relayOn}
                paused={paused}
                canSend={text.trim() !== "" && !sending}
                onSend={send}
                canSendImage={!sending}
                onSendImage={sendImage}
                onSendRich={__WINDOWS__ ? sendRich : undefined}
                onSendFile={__WINDOWS__ ? sendFile : undefined}
                empty={
                  <Button
                    variant="link"
                    size="sm"
                    className="px-0"
                    onClick={() => setView("devices")}
                  >
                    {m.goToDevices}
                  </Button>
                }
                action={
                  <label className="flex items-center gap-2 text-sm pointer-coarse:min-h-12">
                    <input
                      type="checkbox"
                      checked={autoOn}
                      onChange={(e) => toggleAuto(e.target.checked)}
                    />
                    {autoSend ? "Auto Sync" : m.autoReceiveOnly}
                  </label>
                }
              />
            </div>

            <div className="flex flex-col gap-6 p-6">
              <FileList />
              <ImageList />
              <IncomingList />
            </div>
          </div>
        )}

        {view === "devices" && (
          <div className="grid flex-1 grid-cols-1 content-start md:grid-cols-2 md:content-stretch">
            <div className="flex flex-col gap-8 bg-card p-6 md:border-r">
              <PairingPanel
                pairing={pairing}
                offerAuto={autoOn ? undefined : () => toggleAuto(true)}
                webPairing={__WEB_PAIRING__}
                relayOn={relayOn}
              />
              <PairedManager
                pairing={pairing}
                online={online}
                viaManual={viaManual}
                viaRelay={relayOn}
                paused={paused}
                onPause={pause}
              />
              {(status || error) && <div className="text-sm">{feedback}</div>}
            </div>

            <section
              aria-labelledby="devices-heading"
              className="flex flex-col gap-2 p-6"
            >
              <h2 id="devices-heading">{m.devices}</h2>
              {devices.length === 0 ? (
                <p className="text-sm text-muted-foreground">{m.noDevices}</p>
              ) : (
                <ul className="flex flex-col border-t text-sm">
                  {devices.map((d) => (
                    <li
                      key={d.id}
                      className="flex flex-wrap items-center gap-x-3 gap-y-1 border-b py-1.5"
                    >
                      <span className="w-24 text-muted-foreground tabular-nums">
                        {d.manual ? m.manual : d.id.slice(0, 8)}
                      </span>
                      <span className="flex-1 tabular-nums">{d.addr}</span>
                      {canPair(d.addr) && (
                        <Button
                          variant="outline"
                          size="sm"
                          aria-label={m.pairWith(d.addr)}
                          disabled={pairing.blocked}
                          onClick={() => pairing.connect(d.addr)}
                        >
                          {m.pair}
                        </Button>
                      )}
                      {d.manual && (
                        <Button
                          variant="ghost"
                          size="sm"
                          aria-label={m.removeAddress(d.addr)}
                          onClick={() => removeAddr(d.addr)}
                        >
                          ✕
                        </Button>
                      )}
                    </li>
                  ))}
                </ul>
              )}
              <div className="mt-1 flex gap-2">
                <label htmlFor="device-addr" className="sr-only">
                  {m.address}
                </label>
                <input
                  id="device-addr"
                  className="h-8 min-w-0 flex-1 py-1 tabular-nums"
                  placeholder={m.address}
                  value={addr}
                  onChange={(e) => setAddr(e.target.value)}
                />
                <Button variant="outline" onClick={add} disabled={!addr.trim()}>
                  {m.add}
                </Button>
              </div>
            </section>
          </div>
        )}

        {view === "settings" && (
          <div className="flex max-w-xl flex-col gap-8 p-6">
            <h2 className="text-base">{m.settings}</h2>
            <div className="flex flex-col gap-2">
              <label htmlFor="device-name" className="text-sm font-semibold">
                {m.deviceName}
              </label>
              <p
                id="device-name-hint"
                className="text-sm text-muted-foreground"
              >
                {m.settingsHint}
              </p>
              <div className="flex gap-2">
                <input
                  id="device-name"
                  aria-describedby="device-name-hint"
                  className="h-9 min-w-0 flex-1"
                  value={name}
                  onChange={(e) => setName(e.target.value)}
                />
                <Button variant="outline" size="lg" onClick={saveName}>
                  {m.saveName}
                </Button>
              </div>
            </div>
            <fieldset className="flex flex-col gap-2">
              <legend className="mb-2 text-sm font-semibold">
                {m.language}
              </legend>
              <Segmented
                options={Object.keys(LANG_NAMES) as Lang[]}
                value={lang}
                label={(l) => LANG_NAMES[l]}
                lang={(l) => l}
                onChange={chooseLang}
              />
            </fieldset>
            <HistorySetting />
            <RelaySetting onChange={setRelayOn} />
            <fieldset className="flex flex-col gap-2">
              <legend className="mb-2 text-sm font-semibold">{m.theme}</legend>
              <Segmented
                options={THEMES}
                value={theme}
                label={(t) => m.themes[t]}
                onChange={setTheme}
              />
            </fieldset>
            <section
              aria-labelledby="about-heading"
              className="flex flex-col gap-2"
            >
              <h2 id="about-heading">{m.about}</h2>
              <p className="text-sm text-muted-foreground">{m.aboutNote}</p>
              <dl className="grid grid-cols-[max-content_1fr] gap-x-6 gap-y-1 text-sm">
                <dt className="text-muted-foreground">{m.version}</dt>
                <dd className="tabular-nums">{__APP_VERSION__}</dd>
                <dt className="text-muted-foreground">{m.ports}</dt>
                <dd className="tabular-nums">
                  47321 {m.portText} · 47322 {m.portPair}
                </dd>
              </dl>
            </section>
            {(status || error) && <div className="text-sm">{feedback}</div>}
          </div>
        )}
      </main>
    </MessagesContext.Provider>
  );
}

function Segmented<T extends string>({
  options,
  value,
  label,
  lang,
  onChange,
}: {
  options: readonly T[];
  value: T;
  label: (o: T) => string;
  lang?: (o: T) => string;
  onChange: (o: T) => void;
}) {
  return (
    <div className="flex self-start rounded-md border p-0.5">
      {options.map((o) => (
        <Button
          key={o}
          lang={lang?.(o)}
          variant={o === value ? "secondary" : "ghost"}
          aria-pressed={o === value}
          onClick={() => o !== value && onChange(o)}
        >
          {label(o)}
        </Button>
      ))}
    </div>
  );
}

export default App;
