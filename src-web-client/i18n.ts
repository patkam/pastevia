export type Lang = "th" | "en";

const en = {
  title: "Pastevia web",
  loading: "Loading…",
  loadFailed:
    "Pastevia could not start in this browser. Reload the page to try again",
  secondTab: "Pastevia is open in another tab",
  connected: "Connected to the relay",
  offline: "Not connected to the relay",
  yourId: "This browser's device id",
  allowHint: "Add this id to the relay's allow.txt and restart the relay",
  pairTitle: "Pair with a desktop",
  pairHint:
    "On the desktop, choose Pair a web browser, then type the code shown there",
  pairingCode: "Pairing code",
  pair: "Pair",
  paired: (name: string) => `Paired with ${name}`,
  codeUsed: "This pairing code was already used",
  dismiss: "Dismiss",
  browserName: "Web browser",
  sendTo: "Send to",
  pasteSend: "Paste from clipboard and send",
  typeHere: "or type / paste here",
  send: "Send",
  sent: "Sent",
  tooLarge: "Text is over 64 KiB",
  clipboardDenied:
    "The browser did not allow clipboard access. Paste here with Ctrl+V, then press Send",
  received: "Received",
  copy: "Copy",
  copied: "Copied",
  pressCopy: "Press Ctrl+C to copy",
  devices: "Devices",
  risk: "Whoever controls the relay's files controls this page and can read what it sends.",
  forget: "Forget this browser",
  forgotten: "This browser was forgotten. Reload the page to start again",
  errors: {
    "text too large": "Text is over 64 KiB",
    "relay not connected": "Not connected to the relay",
    "device offline": "Device offline",
    "device not trusted": "Device not trusted",
    "no reply": "No reply from the device",
    "send failed": "Send failed",
    "check the pairing code": "Check the pairing code",
    "pairing code not found": "Pairing code not found",
    "pairing code already used": "This pairing code was already used",
    "pairing expired": "Pairing expired",
    "pairing failed": "Pairing failed",
    "wrong pairing code or device": "Wrong pairing code or device",
    "pairing timed out": "Pairing timed out",
    "pairing cancelled": "Pairing cancelled",
  } as Record<string, string>,
};

const th: typeof en = {
  title: "Pastevia เว็บ",
  loading: "กำลังโหลด…",
  loadFailed: "เปิด Pastevia ในเบราว์เซอร์นี้ไม่ได้ โหลดหน้าใหม่เพื่อลองอีกครั้ง",
  secondTab: "Pastevia เปิดอยู่ในแท็บอื่น",
  connected: "เชื่อมต่อรีเลย์แล้ว",
  offline: "ยังไม่ได้เชื่อมต่อรีเลย์",
  yourId: "รหัสอุปกรณ์ของเบราว์เซอร์นี้",
  allowHint: "เพิ่มรหัสนี้ใน allow.txt ของรีเลย์ แล้วรีสตาร์ตรีเลย์",
  pairTitle: "จับคู่กับคอมพิวเตอร์",
  pairHint: "ที่คอมพิวเตอร์ เลือกจับคู่เว็บเบราว์เซอร์ แล้วพิมพ์รหัสที่แสดงที่นั่น",
  pairingCode: "รหัสจับคู่",
  pair: "จับคู่",
  paired: (name: string) => `จับคู่กับ ${name} แล้ว`,
  codeUsed: "รหัสจับคู่นี้ถูกใช้ไปแล้ว",
  dismiss: "ปิด",
  browserName: "เว็บเบราว์เซอร์",
  sendTo: "ส่งถึง",
  pasteSend: "วางจากคลิปบอร์ดแล้วส่ง",
  typeHere: "หรือพิมพ์ / วางที่นี่",
  send: "ส่ง",
  sent: "ส่งแล้ว",
  tooLarge: "ข้อความเกิน 64 KiB",
  clipboardDenied: "เบราว์เซอร์ไม่อนุญาตให้อ่านคลิปบอร์ด วางที่นี่ด้วย Ctrl+V แล้วกดส่ง",
  received: "ได้รับ",
  copy: "คัดลอก",
  copied: "คัดลอกแล้ว",
  pressCopy: "กด Ctrl+C เพื่อคัดลอก",
  devices: "อุปกรณ์",
  risk: "ใครคุมไฟล์ของรีเลย์ก็คุมหน้านี้และอ่านสิ่งที่ส่งได้",
  forget: "ลืมเบราว์เซอร์นี้",
  forgotten: "ลืมเบราว์เซอร์นี้แล้ว โหลดหน้าใหม่เพื่อเริ่มอีกครั้ง",
  errors: {
    "text too large": "ข้อความเกิน 64 KiB",
    "relay not connected": "ยังไม่ได้เชื่อมต่อรีเลย์",
    "device offline": "อุปกรณ์ออฟไลน์",
    "device not trusted": "อุปกรณ์ไม่น่าเชื่อถือ",
    "no reply": "อุปกรณ์ไม่ตอบ",
    "send failed": "ส่งไม่สำเร็จ",
    "check the pairing code": "ตรวจรหัสจับคู่อีกครั้ง",
    "pairing code not found": "ไม่พบรหัสจับคู่",
    "pairing code already used": "รหัสจับคู่นี้ถูกใช้ไปแล้ว",
    "pairing expired": "การจับคู่หมดเวลา",
    "pairing failed": "จับคู่ไม่สำเร็จ",
    "wrong pairing code or device": "รหัสจับคู่หรืออุปกรณ์ไม่ถูกต้อง",
    "pairing timed out": "จับคู่ไม่ทันเวลา",
    "pairing cancelled": "ยกเลิกการจับคู่แล้ว",
  },
};

export const strings = { th, en };

export type Strings = typeof en;

export function pickLang(language: string): Lang {
  return language.toLowerCase().startsWith("th") ? "th" : "en";
}

export function errorText(t: Strings, label: unknown, fallback: string) {
  return (typeof label === "string" && t.errors[label]) || t.errors[fallback];
}
