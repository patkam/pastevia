# แนวทางการพัฒนา Pastevia

- เริ่ม Windows รุ่นขั้นต่ำเฉพาะข้อความ ไม่มีเซิร์ฟเวอร์หรือบัญชี
- อ่านเกณฑ์ตรวจรับและสถาปัตยกรรมก่อนแก้ไข
- ใช้ pnpm, Biome, React/TS, Rust แยก API เนทีฟด้วย trait
- ไม่ออกแบบการเข้ารหัสที่ไม่ปลอดภัย เปิดซิงก์อัตโนมัติด้วยความสมัครใจ
- เก็บเฉพาะข้อความที่ได้รับ เข้ารหัสบนดิสก์ จำกัดจำนวนและอายุ ล้างได้ ห้ามเก็บข้อความที่ copy เองหรือที่ส่งออก
- จำกัดรายการอนุญาต Tauri IPC และตรวจข้อมูลภายนอกทั้งหมด
- ห้ามเขียน comment ในโค้ดและไฟล์ตั้งค่า (รวม doc comment `///` `//!` `/** */` และ `// SAFETY:`) ให้ชื่อและการทดสอบอธิบายเจตนาแทน ยกเว้น directive ที่เครื่องมือต้องใช้ เช่น shebang `#!`, `/// <reference ...>`, `biome-ignore`
- เพิ่มการทดสอบหน่วยและการถดถอย ใช้ mock สำหรับระบบและเครือข่าย
- รัน pnpm lint, pnpm test, cargo fmt --check, cargo clippy, cargo test, cargo cov, gofmt, go vet, go test เมื่อกำหนดไว้ และบันทึกผลจริง
- coverage ต้องไม่ต่ำกว่า 95% ทั้ง src-app และ src-web (pnpm test), src-core (cargo cov) และ relay (go test -coverprofile)
- ไม่อ้างว่าทดสอบ macOS/iOS/Linux บน Windows
- ไม่ commit ความลับหรือเปลี่ยนขอบเขตโดยไม่รายงาน
- รายงานไฟล์ที่เปลี่ยน หลักฐานทดสอบ ความเสี่ยง และงานคงเหลือ

## คำสั่งตรวจสอบ

```powershell
pnpm lint
pnpm test
pnpm build
pnpm --filter pastevia-site build   # เว็บไซต์ static ใน src-web/dist
cd src-core
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo audit
cargo cov      # coverage ≥ 95% lines (cargo-llvm-cov)
cargo build -p pastevia-proto --target wasm32-unknown-unknown
cargo clippy -p pastevia-proto --target wasm32-unknown-unknown -- -D warnings
cargo clippy -p pastevia-wasm --target wasm32-unknown-unknown -- -D warnings
cargo test -p pastevia-wasm --target wasm32-unknown-unknown --test browser   # ต้องตั้ง CHROMEDRIVER
cd ../relay
gofmt -l .     # ต้องไม่พิมพ์อะไร
go vet ./...
go test -coverprofile=cover.out ./...
go tool cover -func=cover.out   # total ≥ 95%
```
