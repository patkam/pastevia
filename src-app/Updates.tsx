import { Channel, invoke } from "@tauri-apps/api/core";
import { Download } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import { CardDescription } from "@/components/ui/card";
import { Label } from "@/components/ui/label";
import { Panel } from "@/components/ui/panel";
import { Switch } from "@/components/ui/switch";
import { useMessages } from "./i18n";

const CHECK_EVERY_MS = 24 * 3_600_000;

type State =
  | { phase: "idle" | "checking" | "newest" | "unreachable" }
  | { phase: "found" | "failed"; version: string }
  | { phase: "installing"; version: string; percent?: number };

type Downloaded = { received: number; total: number | null };

export function useUpdateChecks() {
  const [on, setOn] = useState(false);
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    invoke<boolean>("update_checks").then(
      (saved) => setOn(saved === true),
      () => {},
    );
  }, []);

  const choose = async (next: boolean) => {
    try {
      await invoke("set_update_checks", { on: next });
      setOn(next);
      setFailed(false);
    } catch {
      setFailed(true);
    }
  };

  return { on, choose, failed };
}

export function UpdateChecks({
  checks,
}: {
  checks: ReturnType<typeof useUpdateChecks>;
}) {
  const m = useMessages();
  return (
    <div className="flex flex-col gap-1">
      <Label className="cursor-pointer gap-2.5 pointer-coarse:min-h-11">
        <Switch
          aria-describedby="update-checks-hint"
          checked={checks.on}
          onCheckedChange={(on) => checks.choose(on)}
        />
        {m.updateChecks}
      </Label>
      <CardDescription id="update-checks-hint">
        {m.updateChecksHint}
      </CardDescription>
      {checks.failed && (
        <p role="alert" className="text-sm text-destructive">
          {m.settingsNotSaved}
        </p>
      )}
    </div>
  );
}

export function useUpdates(desktop: boolean) {
  const checks = useUpdateChecks();
  const [canUpdate, setCanUpdate] = useState<boolean | null>(null);
  const [state, setState] = useState<State>({ phase: "idle" });

  useEffect(() => {
    if (!desktop) return;
    invoke<boolean>("can_update").then(
      (can) => setCanUpdate(can === true),
      () => setCanUpdate(false),
    );
  }, [desktop]);

  const checkQuietly = useCallback(async () => {
    const version = await invoke<string | null>("find_update").catch(
      () => null,
    );
    if (!version) return;
    setState((now) =>
      now.phase === "installing" ? now : { phase: "found", version },
    );
  }, []);

  const watches = canUpdate === true && checks.on;
  useEffect(() => {
    if (!watches) return;
    checkQuietly();
    const timer = setInterval(checkQuietly, CHECK_EVERY_MS);
    return () => clearInterval(timer);
  }, [watches, checkQuietly]);

  const check = async () => {
    setState({ phase: "checking" });
    try {
      const version = await invoke<string | null>("find_update");
      setState(version ? { phase: "found", version } : { phase: "newest" });
    } catch {
      setState({ phase: "unreachable" });
    }
  };

  const install = async (version: string) => {
    setState({ phase: "installing", version });
    const progress = new Channel<Downloaded>();
    progress.onmessage = ({ received, total }) => {
      if (!total) return;
      const percent = Math.floor((received / total) * 100);
      setState((now) =>
        now.phase === "installing" ? { ...now, percent } : now,
      );
    };
    try {
      await invoke("install_update", { progress });
    } catch {
      setState({ phase: "failed", version });
    }
  };

  return { canUpdate, state, checks, check, install };
}

type Updates = ReturnType<typeof useUpdates>;

export function UpdateButton({
  updates: { state },
  onOpen,
}: {
  updates: Updates;
  onOpen: () => void;
}) {
  const m = useMessages();
  if (!("version" in state)) return null;
  return (
    <Button variant="outline" size="sm" className="h-8 px-2" onClick={onOpen}>
      <Download aria-hidden />
      {m.updateReady(state.version)}
    </Button>
  );
}

export function UpdateSetting({
  updates: { canUpdate, state, checks, check, install },
}: {
  updates: Updates;
}) {
  const m = useMessages();
  if (canUpdate === null) return null;
  if (!canUpdate) {
    return (
      <Panel id="updates-heading" title={m.updates}>
        <CardDescription>{m.updateCannot}</CardDescription>
      </Panel>
    );
  }
  return (
    <Panel id="updates-heading" title={m.updates}>
      {"version" in state ? (
        <>
          <p className="text-sm">{m.updateFound(state.version)}</p>
          <CardDescription>{m.updateHow}</CardDescription>
          {state.phase === "installing" ? (
            <div className="flex flex-col gap-1">
              <progress
                aria-label={m.updateDownloading}
                className="h-1.5 w-full accent-accent"
                max={100}
                value={state.percent}
              />
              <p role="status" className="text-sm">
                {state.percent === 100
                  ? m.updateInstalling
                  : m.updateDownloading}
              </p>
            </div>
          ) : (
            <Button
              className="self-start"
              onClick={() => install(state.version)}
            >
              {m.updateInstall}
            </Button>
          )}
          {state.phase === "failed" && (
            <p role="alert" className="text-sm text-destructive">
              {m.updateFailed}
            </p>
          )}
        </>
      ) : (
        <div className="flex flex-wrap items-center gap-3">
          <Button
            variant="outline"
            disabled={state.phase === "checking"}
            onClick={check}
          >
            {state.phase === "checking" ? m.updateChecking : m.updateCheck}
          </Button>
          {state.phase === "newest" && (
            <p role="status" className="text-sm">
              {m.updateNewest}
            </p>
          )}
          {state.phase === "unreachable" && (
            <p role="alert" className="text-sm text-destructive">
              {m.updateUnreachable}
            </p>
          )}
        </div>
      )}
      <UpdateChecks checks={checks} />
    </Panel>
  );
}
