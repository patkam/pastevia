import { invoke } from "@tauri-apps/api/core";
import { useState } from "react";
import { Button } from "@/components/ui/button";

// Placeholder until device discovery exists.
const MOCK_DEVICES = ["โน้ตบุ๊กที่ทำงาน", "คอมพิวเตอร์ที่บ้าน"];

// Rust returns fixed English labels; map them to UI text.
const ERROR_TEXT: Record<string, string> = {
  "clipboard has no text": "คลิปบอร์ดไม่มีข้อความ",
  "text exceeds 64 KiB": "ข้อความยาวเกิน 64 KiB",
};

function App() {
  const [text, setText] = useState("");
  const [status, setStatus] = useState("");
  const [error, setError] = useState("");

  async function run(action: () => Promise<void>, done: string) {
    try {
      await action();
      setError("");
      setStatus(done);
    } catch (e) {
      setStatus("");
      setError(ERROR_TEXT[String(e)] ?? "ใช้คลิปบอร์ดไม่ได้");
    }
  }

  const paste = () =>
    run(async () => setText(await invoke<string>("read_clipboard")), "วางแล้ว");
  const copy = () => run(() => invoke("write_clipboard", { text }), "คัดลอกแล้ว");

  return (
    <main className="mx-auto flex min-h-screen max-w-xl flex-col gap-6 p-8">
      <h1 className="text-3xl font-semibold">Pastevia</h1>

      <section aria-labelledby="devices-heading">
        <h2 id="devices-heading" className="font-medium">
          อุปกรณ์ (จำลอง)
        </h2>
        <ul className="text-muted-foreground">
          {MOCK_DEVICES.map((name) => (
            <li key={name}>{name}</li>
          ))}
        </ul>
      </section>

      <div className="flex flex-col gap-2">
        <label htmlFor="clip-text" className="font-medium">
          ข้อความ
        </label>
        <textarea
          id="clip-text"
          className="min-h-40 rounded-md border p-2"
          value={text}
          onChange={(e) => setText(e.target.value)}
        />
        {!text.trim() && <p className="text-muted-foreground">ยังไม่มีข้อความ</p>}
      </div>

      <div className="flex gap-2">
        <Button onClick={paste}>วางจากคลิปบอร์ด</Button>
        <Button onClick={copy} disabled={!text.trim()}>
          คัดลอก
        </Button>
      </div>

      {status && <p role="status">{status}</p>}
      {error && (
        <p role="alert" className="text-destructive">
          {error}
        </p>
      )}
    </main>
  );
}

export default App;
