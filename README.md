# Pastevia

Pastevia ซิงก์ข้อความในคลิปบอร์ดระหว่างอุปกรณ์ในเครือข่ายเดียวกัน รุ่นแรกเริ่มบน Windows เฉพาะข้อความ ไม่มีเซิร์ฟเวอร์หรือบัญชี ข้อความที่ได้รับเก็บแบบเข้ารหัสบนเครื่องได้สูงสุด 50 รายการ 7 วัน และปิดได้

สถานะ: MVP 0.1.0 สำหรับ Windows 11 (build ในเครื่อง ยังไม่เผยแพร่) จับคู่อุปกรณ์ ซิงก์ข้อความด้วยมือหรืออัตโนมัติผ่าน LAN ที่เข้ารหัส

## ติดตั้ง (Windows 11)

1. สร้างตัวติดตั้งด้วย `pnpm tauri build` ได้ไฟล์ `src-core/target/release/bundle/nsis/Pastevia_0.1.0_x64-setup.exe`
2. ตรวจ checksum ให้ตรงกับ `SHA256SUMS.txt` ที่อยู่ข้างไฟล์:

   ```powershell
   Get-FileHash -Algorithm SHA256 .\Pastevia_0.1.0_x64-setup.exe
   ```

   checksum ที่อยู่ข้างไฟล์ตรวจได้แค่ว่าไฟล์ดาวน์โหลดมาไม่เสียหาย ตรวจไม่ได้ว่าไฟล์ถูกสลับ เพราะผู้ที่สลับไฟล์ติดตั้งสลับ `SHA256SUMS.txt` ไปพร้อมกันได้

3. รันตัวติดตั้ง ตัวติดตั้งติดตั้งให้ทุกผู้ใช้ จึงขอสิทธิ์ผู้ดูแล (UAC) ตัวติดตั้งยังไม่ได้เซ็นรหัส Windows SmartScreen จึงอาจเตือน
4. ตัวติดตั้งเพิ่มกฎ Windows Firewall ขาเข้าเฉพาะเครือข่าย Private ผูกกับ `pastevia.exe`: TCP 47321 (ซิงก์), TCP 47322 (จับคู่), UDP 5353 (mDNS) บนเครือข่าย Public หรือ Domain จะไม่มีกฎให้แอปรับการเชื่อมต่อ ให้ตั้งเครือข่ายบ้านเป็น Private (เครื่องที่เข้าโดเมนต้องให้ผู้ดูแลเพิ่มกฎเอง)
5. ถอนการติดตั้งจาก Settings > Apps การถอนจะลบกฎ firewall ทั้งสามด้วย

## ข้อกำหนดเบื้องต้น (Windows 11)

ติดตั้งเครื่องมือต่อไปนี้ แล้วตรวจสอบด้วยคำสั่งในวงเล็บ

- Git (`git --version`)
- Node.js LTS (`node -v`)
- pnpm (`pnpm -v`) — เวอร์ชันที่ใช้กำหนดไว้ใน `packageManager` ของ `package.json`
- Rust ผ่าน rustup ชุดเครื่องมือ MSVC (`rustc -V`, `cargo -V`)
- Visual Studio Build Tools พร้อมชุดงาน "Desktop development with C++"
- WebView2 (มีมากับ Windows 11)
- cargo-llvm-cov สำหรับวัด coverage ฝั่ง Rust (`rustup component add llvm-tools-preview` แล้ว `cargo install cargo-llvm-cov --locked`)
- สำหรับ web client (`pnpm build:web`): LLVM clang ที่ `C:/Program Files/LLVM/bin/clang.exe` (`winget install --id LLVM.LLVM -e`) ตามที่ `src-core/.cargo/config.toml` ชี้ไว้, target `wasm32-unknown-unknown` (`rustup target add wasm32-unknown-unknown`) และ `wasm-bindgen-cli` เวอร์ชันเดียวกับ crate `wasm-bindgen` (ตอนนี้ 0.2.130: `cargo install wasm-bindgen-cli --version 0.2.130 --locked`)
- ChromeDriver รุ่นตรงกับ Chrome สำหรับ test ของ WASM ในเบราว์เซอร์ (ตั้ง `CHROMEDRIVER` เป็น path ของ `chromedriver.exe`)

ติดตั้งด้วย winget ได้ดังนี้:

```powershell
winget install --id Rustlang.Rustup -e
winget install --id Microsoft.VisualStudio.2022.BuildTools -e --override "--quiet --wait --norestart --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
```

รายละเอียดเพิ่มเติม: [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/)

## โครงสร้างโปรเจกต์

- `src-app/` — ส่วนหน้า React + TypeScript ที่รันใน webview
- `src-core/` — ส่วนหลัง Rust ของ Tauri (หน้าต่าง, API ระบบ เช่นคลิปบอร์ด, config และสิทธิ์ IPC)
- `relay/` — relay ภาษา Go สำหรับส่งข้ามเครือข่าย วิธี deploy เอง: [relay/README.md](relay/README.md)

## เริ่มพัฒนา

```powershell
pnpm install
pnpm tauri dev
```

ปิด Pastevia ที่ติดตั้งไว้ก่อน (คลิกขวาที่ไอคอนในถาด > ออก) ตัว dev ใช้ id, พอร์ต และโฟลเดอร์ข้อมูลเดียวกับตัวที่ติดตั้ง ถ้าตัวที่ติดตั้งยังรันอยู่ ตัว dev จะปิดตัวเองแล้วแสดงหน้าต่างของตัวที่ติดตั้งแทน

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
