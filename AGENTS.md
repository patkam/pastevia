# แนวทางการพัฒนา Pastevia

- เริ่ม Windows รุ่นขั้นต่ำเฉพาะข้อความ ไม่มีเซิร์ฟเวอร์ บัญชี หรือประวัติ
- อ่านเกณฑ์ตรวจรับและสถาปัตยกรรมก่อนแก้ไข
- ใช้ pnpm, Biome, React/TS, Rust แยก API เนทีฟด้วย trait
- ไม่ออกแบบการเข้ารหัสที่ไม่ปลอดภัย ไม่บันทึกเนื้อหาคลิปบอร์ด เปิดซิงก์อัตโนมัติด้วยความสมัครใจ
- จำกัดรายการอนุญาต Tauri IPC และตรวจข้อมูลภายนอกทั้งหมด
- เพิ่มการทดสอบหน่วยและการถดถอย ใช้ mock สำหรับระบบและเครือข่าย
- รัน pnpm lint, pnpm test, cargo fmt --check, cargo clippy, cargo test เมื่อกำหนดไว้ และบันทึกผลจริง
- ไม่อ้างว่าทดสอบ macOS/iOS/Linux บน Windows
- ไม่ commit ความลับหรือเปลี่ยนขอบเขตโดยไม่รายงาน
- รายงานไฟล์ที่เปลี่ยน หลักฐานทดสอบ ความเสี่ยง และงานคงเหลือ

## คำสั่งตรวจสอบ

```powershell
pnpm lint
pnpm test
pnpm build
cd src-tauri
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```
