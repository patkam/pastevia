# Pastevia

Pastevia ซิงก์ข้อความในคลิปบอร์ดระหว่างอุปกรณ์ในเครือข่ายเดียวกัน รุ่นแรกเริ่มบน Windows เฉพาะข้อความ ไม่มีเซิร์ฟเวอร์ บัญชี หรือประวัติ

สถานะ: โครงโครงการ (PV-01) ยังไม่มีฟีเจอร์ซิงก์

## ข้อกำหนดเบื้องต้น (Windows 11)

ติดตั้งเครื่องมือต่อไปนี้ แล้วตรวจสอบด้วยคำสั่งในวงเล็บ

- Git (`git --version`)
- Node.js LTS (`node -v`)
- pnpm (`pnpm -v`) — เวอร์ชันที่ใช้กำหนดไว้ใน `packageManager` ของ `package.json`
- Rust ผ่าน rustup ชุดเครื่องมือ MSVC (`rustc -V`, `cargo -V`)
- Visual Studio Build Tools พร้อมชุดงาน "Desktop development with C++"
- WebView2 (มีมากับ Windows 11)
- cargo-llvm-cov สำหรับวัด coverage ฝั่ง Rust (`rustup component add llvm-tools-preview` แล้ว `cargo install cargo-llvm-cov --locked`)
- cargo-llvm-cov สำหรับวัด coverage ฝั่ง Rust (`rustup component add llvm-tools-preview` แล้ว `cargo install cargo-llvm-cov --locked`)

ติดตั้งด้วย winget ได้ดังนี้:

```powershell
winget install --id Rustlang.Rustup -e
winget install --id Microsoft.VisualStudio.2022.BuildTools -e --override "--quiet --wait --norestart --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
```

รายละเอียดเพิ่มเติม: [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/)

## โครงสร้างโปรเจกต์

- `src-app/` — ส่วนหน้า React + TypeScript ที่รันใน webview
- `src-core/` — ส่วนหลัง Rust ของ Tauri (หน้าต่าง, API ระบบ เช่นคลิปบอร์ด, config และสิทธิ์ IPC)

## เริ่มพัฒนา

```powershell
pnpm install
pnpm tauri dev
```

## ตรวจโค้ดและทดสอบ

```powershell
pnpm lint      # Biome
pnpm test      # Vitest + coverage ≥ 95%
pnpm build     # tsc + vite build
cd src-core
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo cov      # coverage ≥ 95% lines (cargo-llvm-cov)
```

## เทคโนโลยี

Tauri v2, React, TypeScript, Vite, Tailwind CSS v4, shadcn/ui, Biome, Vitest, Rust

## สัญญาอนุญาต

[MIT](LICENSE)

## Pre-commit hook

`pnpm install` ตั้งค่า `core.hooksPath` เป็น `.githooks` ให้อัตโนมัติ ทุก commit จะรันคำสั่งตรวจทั้งหมดข้างบน (ยกเว้น `vite build`) ถ้ามีข้อใดไม่ผ่าน commit จะถูกยกเลิก hook ตรวจไฟล์ใน working tree ไม่ใช่เฉพาะส่วนที่ stage ไว้ ให้ stage ไฟล์ที่แก้ทั้งหมดก่อน commit
