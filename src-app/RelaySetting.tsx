import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import { CardDescription } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Panel } from "@/components/ui/panel";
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
    <Panel id="relay-heading" title={m.relay}>
      <CardDescription id="relay-hint">{m.relayHint}</CardDescription>
      <Label className="flex-col items-start gap-1">
        {m.relayAddr}
        <Input
          aria-describedby="relay-hint"
          value={addr}
          onChange={(e) => setAddr(e.target.value)}
        />
      </Label>
      <Label className="flex-col items-start gap-1">
        {m.relayPin}
        <Input
          className="font-mono"
          spellCheck={false}
          value={pin}
          onChange={(e) => setPin(e.target.value)}
        />
      </Label>
      <div className="flex gap-2">
        <Button
          onClick={() => save(addr.trim() || pin.trim() ? { addr, pin } : null)}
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
    </Panel>
  );
}
