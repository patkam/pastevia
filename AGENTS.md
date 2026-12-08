# แนวทางการพัฒนา Pastevia

- เริ่ม Windows รุ่นขั้นต่ำเฉพาะข้อความ ไม่มีเซิร์ฟเวอร์หรือบัญชี
- อ่านเกณฑ์ตรวจรับและสถาปัตยกรรมก่อนแก้ไข
- ใช้ pnpm, Biome, React/TS, Rust แยก API เนทีฟด้วย trait
- ไม่ออกแบบการเข้ารหัสที่ไม่ปลอดภัย เปิดซิงก์อัตโนมัติด้วยความสมัครใจ
- เก็บเฉพาะข้อความที่ได้รับ เข้ารหัสบนดิสก์ จำกัดจำนวนและอายุ ล้างได้ ห้ามเก็บข้อความที่ copy เองหรือที่ส่งออก
- จำกัดรายการอนุญาต Tauri IPC และตรวจข้อมูลภายนอกทั้งหมด
- ห้ามเขียน comment ในโค้ดและไฟล์ตั้งค่า (รวม doc comment `///` `//!` `/** */` และ `// SAFETY:`) ให้ชื่อและการทดสอบอธิบายเจตนาแทน ยกเว้น directive ที่เครื่องมือต้องใช้ เช่น shebang `#!`, `/// <reference ...>`, `biome-ignore`
- เพิ่มการทดสอบหน่วยและการถดถอย ใช้ mock สำหรับระบบและเครือข่าย
- รัน pnpm lint, pnpm test, cargo fmt --check, cargo clippy, cargo test, cargo cov เมื่อกำหนดไว้ และบันทึกผลจริง
- coverage ต้องไม่ต่ำกว่า 95% ทั้ง src-app (pnpm test) และ src-core (cargo cov)
- ไม่อ้างว่าทดสอบ macOS/iOS/Linux บน Windows
- ไม่ commit ความลับหรือเปลี่ยนขอบเขตโดยไม่รายงาน
- รายงานไฟล์ที่เปลี่ยน หลักฐานทดสอบ ความเสี่ยง และงานคงเหลือ

## คำสั่งตรวจสอบ

```powershell
pnpm lint
pnpm test
pnpm build
cd src-core
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo cov      # coverage ≥ 95% lines (cargo-llvm-cov)
```
