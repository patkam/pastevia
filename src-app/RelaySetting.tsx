import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/panel";
import { explain, useMessages } from "./i18n";

type Relay = { addr: string; pin: string };

export function RelaySetting({
  onChange,
}: {
  onChange: (on: boolean) => void;
}) {
  const m = useMessages();
  const [addr, setAddr] = useState("");
  const [pin, setPin] = useState("");
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    invoke<Relay | null>("relay_config").then(
      (r) => {
        setAddr(r?.addr ?? "");
        setPin(r?.pin ?? "");
      },
      () => {},
    );
  }, []);

  async function save(relay: Relay | null) {
    try {
      await invoke("set_relay", { relay });
      setError(null);
      if (relay === null) {
        setAddr("");
        setPin("");
      }
      onChange(relay !== null);
    } catch (e) {
      setError(String(e));
    }
  }

  return (
    <Card>
      <fieldset className="flex flex-col gap-2">
        <legend className="mb-2 text-sm font-semibold">{m.relay}</legend>
        <p id="relay-hint" className="text-sm text-muted-foreground">
          {m.relayHint}
        </p>
        <label className="flex flex-col gap-1 text-sm">
          {m.relayAddr}
          <input
            aria-describedby="relay-hint"
            value={addr}
            onChange={(e) => setAddr(e.target.value)}
          />
        </label>
        <label className="flex flex-col gap-1 text-sm">
          {m.relayPin}
          <input
            className="font-mono"
            spellCheck={false}
            value={pin}
            onChange={(e) => setPin(e.target.value)}
          />
        </label>
        <div className="flex gap-2">
          <Button
            onClick={() =>
              save(addr.trim() || pin.trim() ? { addr, pin } : null)
            }
          >
            {m.relaySave}
          </Button>
          <Button variant="outline" onClick={() => save(null)}>
            {m.relayClear}
          </Button>
        </div>
        {error !== null && (
          <p role="alert" className="text-sm text-destructive">
            {explain(m, { code: error, fallback: "relayFailed" })}
          </p>
        )}
      </fieldset>
    </Card>
  );
}
