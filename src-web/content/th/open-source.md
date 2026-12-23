---

title: โอเพนซอร์ส
summary: อ่านโค้ด รายงานบั๊ก เสนอความคิด หรือส่ง pull request
---

Pastevia เผยแพร่ภายใต้[สัญญาอนุญาต MIT](repo:LICENSE) โค้ดทั้งแอป relay และเว็บไซต์นี้อยู่ใน [patkam/pastevia](https://github.com/patkam/pastevia)

## ช่วยได้อย่างไร {#help}

- **ลองใช้จริง** สิ่งที่อยากให้ช่วยมากที่สุดคือทดสอบระหว่างคอมพิวเตอร์สองเครื่องบนเครือข่ายจริง
- **รายงานบั๊กหรือเสนอฟีเจอร์** ผ่าน [GitHub issue](https://github.com/patkam/pastevia/issues/new/choose) อย่าใส่เนื้อหาคลิปบอร์ด รหัสจับคู่ หรือกุญแจ
- **แจ้งช่องโหว่** แบบส่วนตัวตาม [SECURITY.md](repo:SECURITY.md)
- **ส่ง pull request** ตาม [CONTRIBUTING.md](repo:CONTRIBUTING.md) ถ้าเป็นเรื่องใหญ่ให้เปิด issue คุยกันก่อน
- **แปลหรือแก้คำ** ข้อความของแอปอยู่ใน [i18n.ts](repo:src-app/i18n.ts) ข้อความของเว็บไซต์อยู่ใน [src-web/content](repo:src-web/content)

## เริ่มพัฒนา {#setup}

ติดตั้งเครื่องมือตาม [README](repo:README.md) แล้วรัน:

```powershell
pnpm install
pnpm tauri dev
```

ก่อนส่ง pull request ให้รันคำสั่งตรวจทั้งหมดใน [AGENTS.md](repo:AGENTS.md)
