import { invoke } from "@tauri-apps/api/core";
import {
  type FormEvent,
  type ReactNode,
  useEffect,
  useRef,
  useState,
} from "react";
import { Button } from "@/components/ui/button";
import { explain, useMessages } from "./i18n";

export type AccountDevice = {
  id: string;
  name: string;
  own: boolean;
  paired: boolean;
  member: boolean;
  listed: boolean;
  addable: boolean;
  by: string | null;
  drops: string[];
};

export type Approval =
  | { step: "idle" | "waiting" }
  | { step: "showing"; code: string }
  | { step: "asking" | "checking"; code: string; peer: string }
  | { step: "joined" | "approved" | "dialing" | "typing"; peer: string }
  | { step: "failed"; reason: string };

export type AccountStatus = {
  state: "off" | "signedOut" | "waiting" | "signedIn";
  devices: AccountDevice[];
  joined: boolean;
  canJoin: boolean;
  revoked: boolean;
  approval: Approval;
  offline: boolean;
  relay: boolean;
  error: string | null;
};

type Act = (command: string, args?: Record<string, unknown>) => void;

const FAST_MS = 500;
const LIST_MS = 5000;
const OVER = new Set(["idle", "joined", "approved", "failed"]);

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
  const box = useRef<HTMLFieldSetElement>(null);
  const place = `${status.state} ${status.approval.step}`;
  const shown = useRef(place);
  const signedIn = status.state === "signedIn";
  const running = !OVER.has(status.approval.step);

  useEffect(() => {
    if (shown.current === place) return;
    shown.current = place;
    if (document.activeElement === document.body) box.current?.focus();
  }, [place]);

  useEffect(() => {
    if (!running) return;
    const timer = setInterval(reload, FAST_MS);
    return () => clearInterval(timer);
  }, [running, reload]);

  useEffect(() => {
    if (!signedIn) return;
    const ask = () => invoke("account_refresh").catch(() => {});
    ask();
    const timer = setInterval(ask, LIST_MS);
    return () => clearInterval(timer);
  }, [signedIn]);

  async function call(command: string, args?: Record<string, unknown>) {
    setBusy(true);
    setError(null);
    try {
      await (args ? invoke(command, args) : invoke(command));
    } catch (e) {
      setError(String(e));
    }
    await reload();
    setBusy(false);
  }

  const problem = error ?? (status.revoked ? null : status.error);
  return (
    <fieldset
      ref={box}
      tabIndex={-1}
      className="flex flex-col gap-3 outline-none"
    >
      <legend className="mb-2 text-sm font-semibold">{m.account}</legend>
      <p className="text-sm text-muted-foreground">{m.accountHint}</p>
      {status.state === "signedOut" && !status.revoked && (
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
      {signedIn && (
        <>
          <Devices status={status} busy={busy || running} act={call} />
          {status.offline && (
            <p role="status" className="text-sm text-muted-foreground">
              {m.accountOffline}
            </p>
          )}
          <ApprovalPanel approval={status.approval} busy={busy} act={call} />
          {!running && !status.revoked && (
            <Joining status={status} busy={busy} act={call} />
          )}
        </>
      )}
      {status.revoked && (
        <p role="status" className="text-sm">
          {m.revokedNote}
        </p>
      )}
      <div className="flex flex-wrap gap-2 empty:hidden">
        {signedIn && (
          <>
            <Button
              variant="outline"
              disabled={busy}
              onClick={() => call("account_sign_out")}
            >
              {m.signOut}
            </Button>
            <Confirm
              label={m.deleteAccount}
              question={m.deleteAccountAsk}
              yes={m.deleteAccountYes}
              busy={busy}
              onYes={() => call("account_delete")}
            />
          </>
        )}
        {(signedIn || status.revoked || status.error !== null) && (
          <Confirm
            label={m.resetIdentity}
            question={m.resetIdentityAsk}
            yes={m.resetIdentityYes}
            busy={busy}
            onYes={() => call("account_reset")}
          />
        )}
      </div>
      {problem !== null && (
        <p role="alert" className="text-sm text-destructive">
          {explain(m, { code: problem, fallback: "accountFailed" })}
        </p>
      )}
    </fieldset>
  );
}

function Confirm({
  label,
  name,
  question,
  yes,
  busy,
  onYes,
}: {
  label: string;
  name?: string;
  question: string;
  yes: string;
  busy: boolean;
  onYes: () => void;
}) {
  const m = useMessages();
  const [asking, setAsking] = useState(false);
  if (!asking) {
    return (
      <Button
        variant="ghost"
        aria-label={name}
        disabled={busy}
        onClick={() => setAsking(true)}
      >
        {label}
      </Button>
    );
  }
  return (
    <div className="flex basis-full flex-col gap-2 rounded-md bg-muted p-3">
      <p className="text-sm">{question}</p>
      <div className="flex gap-2">
        <Button
          variant="destructive"
          disabled={busy}
          onClick={() => {
            setAsking(false);
            onYes();
          }}
        >
          {yes}
        </Button>
        <Button autoFocus variant="outline" onClick={() => setAsking(false)}>
          {m.cancel}
        </Button>
      </div>
    </div>
  );
}

function Devices({
  status,
  busy,
  act,
}: {
  status: AccountStatus;
  busy: boolean;
  act: Act;
}) {
  const m = useMessages();
  const note = (d: AccountDevice) => {
    if (d.own) return m.thisDevice;
    if (d.member && !d.listed) return m.notListed;
    if (d.member) return d.by ? m.approvedBy(d.by) : m.approved;
    return d.paired ? m.pairedOnly : m.notApproved;
  };
  return (
    <ul aria-label={m.accountDevices} className="flex flex-col text-sm">
      {status.devices.map((d) => (
        <li key={d.id} className="flex flex-wrap items-center gap-2 py-1">
          <div className="flex min-w-0 flex-1 flex-col leading-snug">
            <span className="break-words">{d.name}</span>
            <span className="text-xs text-muted-foreground">{note(d)}</span>
          </div>
          {d.addable && (
            <Button
              size="sm"
              disabled={busy}
              aria-label={m.addDevice(d.name)}
              onClick={() => act("account_add", { id: d.id })}
            >
              {m.add}
            </Button>
          )}
          {!status.joined && !d.own && d.paired && !status.revoked && (
            <Button
              size="sm"
              disabled={busy}
              aria-label={m.joinThrough(d.name)}
              onClick={() => act("account_join", { id: d.id })}
            >
              {m.join}
            </Button>
          )}
          {status.joined && !d.own && (
            <Confirm
              label={m.remove}
              name={m.removeDevice(d.name)}
              question={
                d.member
                  ? m.removeAsk([d.name, ...d.drops].join(", "))
                  : m.removeListedAsk(d.name)
              }
              yes={m.remove}
              busy={busy}
              onYes={() => act("account_remove", { id: d.id })}
            />
          )}
        </li>
      ))}
    </ul>
  );
}

function Joining({
  status,
  busy,
  act,
}: {
  status: AccountStatus;
  busy: boolean;
  act: Act;
}) {
  const m = useMessages();
  if (!status.canJoin || status.devices.every((d) => d.own)) return null;
  return (
    <div className="flex flex-col gap-2">
      <p className="text-sm">{status.joined ? m.joinOther : m.joinHint}</p>
      <div className="flex flex-wrap gap-2">
        <Button
          variant={status.joined ? "outline" : "default"}
          disabled={busy}
          onClick={() => act("account_wait")}
        >
          {m.waitApproval}
        </Button>
        {!status.joined && (
          <Confirm
            label={m.startOver}
            question={m.startOverAsk}
            yes={m.startOver}
            busy={busy}
            onYes={() => act("account_start")}
          />
        )}
      </div>
    </div>
  );
}

function CodeText({ code }: { code: string }) {
  const m = useMessages();
  return (
    <output
      aria-label={m.approvalCode}
      className="inline-flex gap-3 self-start rounded-xs bg-selection px-3 py-1 text-4xl leading-tight font-medium tabular-nums text-selection-foreground"
    >
      <span>{code.slice(0, 3)}</span>
      <span>{code.slice(3)}</span>
    </output>
  );
}

function ApprovalPanel({
  approval,
  busy,
  act,
}: {
  approval: Approval;
  busy: boolean;
  act: Act;
}) {
  const m = useMessages();
  const stop = (
    <Button variant="outline" onClick={() => act("account_stop")}>
      {m.cancel}
    </Button>
  );
  const progress = (text: string) => (
    <div className="flex flex-wrap items-center gap-3">
      <p role="status" className="text-sm">
        {text}
      </p>
      {stop}
    </div>
  );
  const panel = (children: ReactNode) => (
    <div className="flex flex-col gap-3 rounded-md bg-muted p-3">
      {children}
    </div>
  );
  switch (approval.step) {
    case "idle":
      return null;
    case "waiting":
      return progress(m.approvalWaiting);
    case "dialing":
      return progress(m.approvalDialing(approval.peer));
    case "typing":
      return panel(
        <CodeEntry peer={approval.peer} busy={busy} act={act} stop={stop} />,
      );
    case "showing":
      return panel(
        <>
          <CodeText code={approval.code} />
          {progress(m.approvalShow)}
        </>,
      );
    case "checking":
      return panel(
        <>
          <CodeText code={approval.code} />
          {progress(m.approvalChecking(approval.peer))}
        </>,
      );
    case "asking":
      return panel(
        <>
          <CodeText code={approval.code} />
          <p className="text-sm font-medium">{m.approvalAsk(approval.peer)}</p>
          <p className="text-sm">{m.approvalAskHint}</p>
          <div className="flex gap-2">
            <Button
              disabled={busy}
              onClick={() => act("account_accept", { accept: true })}
            >
              {m.match}
            </Button>
            <Button
              variant="outline"
              disabled={busy}
              onClick={() => act("account_accept", { accept: false })}
            >
              {m.noMatch}
            </Button>
          </div>
        </>,
      );
    case "joined":
      return (
        <p role="status" className="text-sm">
          {m.joinedThrough(approval.peer)}
        </p>
      );
    case "approved":
      return (
        <p role="status" className="text-sm">
          {m.approvedDevice(approval.peer)}
        </p>
      );
    case "failed":
      return (
        <p role="alert" className="text-sm text-destructive">
          {explain(m, { code: approval.reason, fallback: "approvalFailed" })}
        </p>
      );
  }
}

function CodeEntry({
  peer,
  busy,
  act,
  stop,
}: {
  peer: string;
  busy: boolean;
  act: Act;
  stop: ReactNode;
}) {
  const m = useMessages();
  const [code, setCode] = useState("");
  const field = useRef<HTMLInputElement>(null);
  useEffect(() => field.current?.focus(), []);
  const digits = code.replace(/\s/g, "");
  const ready = /^\d{6}$/.test(digits);
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (ready && !busy) act("account_code", { code: digits });
  };
  return (
    <form onSubmit={submit} className="flex flex-col gap-2">
      <label className="flex flex-col gap-1 text-sm">
        {m.approvalType(peer)}
        <input
          ref={field}
          className="w-40 text-2xl tracking-widest tabular-nums"
          inputMode="numeric"
          autoComplete="off"
          maxLength={7}
          value={code}
          onChange={(e) => setCode(e.target.value)}
        />
      </label>
      <p className="text-sm text-muted-foreground">{m.approvalTypeHint}</p>
      <div className="flex gap-2">
        <Button type="submit" disabled={!ready || busy}>
          {m.approve}
        </Button>
        {stop}
      </div>
    </form>
  );
}
