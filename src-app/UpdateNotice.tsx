import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription } from "@/components/ui/card";
import { useMessages } from "./i18n";
import { findNewerApk } from "./release";

const CHECK_EVERY_MS = 24 * 60 * 60 * 1000;

export function UpdateNotice() {
  const m = useMessages();
  const [version, setVersion] = useState<string | null>(null);
  const [later, setLater] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    let checkedAt = Number.NEGATIVE_INFINITY;
    const check = () => {
      if (document.visibilityState === "hidden") return;
      if (Date.now() - checkedAt < CHECK_EVERY_MS) return;
      const before = checkedAt;
      checkedAt = Date.now();
      findNewerApk(__APP_VERSION__).then(setVersion, () => {
        checkedAt = before;
      });
    };
    check();
    document.addEventListener("visibilitychange", check);
    return () => document.removeEventListener("visibilitychange", check);
  }, []);

  if (!version || version === later) return null;

  const open = () =>
    invoke("open_update_page", { version }).then(
      () => setFailed(false),
      () => setFailed(true),
    );

  return (
    <Card className="shrink-0">
      <CardContent className="flex-row flex-wrap items-center gap-x-3 gap-y-2">
        <div className="min-w-0 flex-1 basis-48 text-sm">
          <p role="status" className="font-semibold">
            {m.apkReady(version)}
          </p>
          <CardDescription>{m.apkHint(__APP_VERSION__)}</CardDescription>
          {failed && (
            <p role="alert" className="text-destructive">
              {m.apkNotOpened}
            </p>
          )}
        </div>
        <div className="flex gap-2">
          <Button onClick={open}>{m.apkOpen}</Button>
          <Button variant="outline" onClick={() => setLater(version)}>
            {m.apkLater}
          </Button>
        </div>
      </CardContent>
    </Card>
  );
}
