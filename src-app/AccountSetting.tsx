import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { explain, useMessages } from "./i18n";

export type AccountDevice = {
  id: string;
  name: string;
  own: boolean;
  paired: boolean;
};

export type AccountStatus = {
  state: "off" | "signedOut" | "waiting" | "signedIn";
  devices: AccountDevice[];
  offline: boolean;
  relay: boolean;
  error: string | null;
};

export function AccountSetting({
  status,
  reload,
}: {
  status: AccountStatus;
  reload: () => Promise<void>;
}) {
  const m = useMessages();
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [asking, setAsking] = useState(false);
  const box = useRef<HTMLFieldSetElement>(null);
  const shown = useRef(status.state);

  useEffect(() => {
    if (shown.current === status.state) return;
    shown.current = status.state;
    setAsking(false);
    if (document.activeElement === document.body) box.current?.focus();
  }, [status.state]);

  async function call(command: string) {
    setBusy(true);
    setError(null);
    try {
      await invoke(command);
    } catch (e) {
      setError(String(e));
    }
    await reload();
    setBusy(false);
  }

  const problem = error ?? status.error;
  return (
    <fieldset
      ref={box}
      tabIndex={-1}
      className="flex flex-col gap-2 outline-none"
    >
      <legend className="mb-2 text-sm font-semibold">{m.account}</legend>
      <p className="text-sm text-muted-foreground">{m.accountHint}</p>
      {status.state === "signedOut" && (
        <div>
          <Button disabled={busy} onClick={() => call("account_sign_in")}>
            {m.signIn}
          </Button>
        </div>
      )}
      {status.state === "waiting" && (
        <div className="flex flex-wrap items-center gap-3">
          <p role="status" className="text-sm">
            {m.signInWaiting}
          </p>
          <Button variant="outline" onClick={() => call("account_cancel")}>
            {m.cancel}
          </Button>
        </div>
      )}
      {status.state === "signedIn" && (
        <>
          <ul aria-label={m.accountDevices} className="flex flex-col text-sm">
            {status.devices.map((d) => (
              <li key={d.id} className="flex items-baseline gap-3 py-1">
                <span className="min-w-0 flex-1 break-words">{d.name}</span>
                <span className="text-xs text-muted-foreground">
                  {d.own ? m.thisDevice : d.paired ? m.trusted : m.notTrusted}
                </span>
              </li>
            ))}
          </ul>
          {status.offline && (
            <p role="status" className="text-sm text-muted-foreground">
              {m.accountOffline}
            </p>
          )}
          {asking ? (
            <div className="flex flex-col gap-2">
              <p className="text-sm">{m.deleteAccountAsk}</p>
              <div className="flex gap-2">
                <Button
                  variant="destructive"
                  disabled={busy}
                  onClick={() => call("account_delete")}
                >
                  {m.deleteAccountYes}
                </Button>
                <Button
                  autoFocus
                  variant="outline"
                  onClick={() => setAsking(false)}
                >
                  {m.cancel}
                </Button>
              </div>
            </div>
          ) : (
            <div className="flex gap-2">
              <Button
                variant="outline"
                disabled={busy}
                onClick={() => call("account_sign_out")}
              >
                {m.signOut}
              </Button>
              <Button variant="ghost" onClick={() => setAsking(true)}>
                {m.deleteAccount}
              </Button>
            </div>
          )}
        </>
      )}
      {problem !== null && (
        <p role="alert" className="text-sm text-destructive">
          {explain(m, { code: problem, fallback: "accountFailed" })}
        </p>
      )}
    </fieldset>
  );
}
