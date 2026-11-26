import { Button } from "@/components/ui/button";

function App() {
  return (
    <main className="flex min-h-screen flex-col items-center justify-center gap-4 p-8">
      <h1 className="text-3xl font-semibold">Pastevia</h1>
      <p className="text-muted-foreground">ยังไม่มีอุปกรณ์ที่เชื่อมต่อ</p>
      <Button disabled>เชื่อมต่ออุปกรณ์</Button>
    </main>
  );
}

export default App;
