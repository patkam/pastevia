# Pastevia

Pastevia ส่งข้อความในคลิปบอร์ดระหว่างอุปกรณ์ที่จับคู่กันแล้ว โดยตรงและเข้ารหัสในวง LAN ไม่ต้องมีบัญชี

สถานะ: `1.0.0` รุ่นเสถียรแรก รองรับ Windows 11 และ web client แพลตฟอร์มอื่นยังเป็นรุ่นทดลอง อ่าน[สิ่งที่ทำได้และข้อจำกัด](docs/releases/1.0.0.md)ก่อนใช้

| แพลตฟอร์ม            | สถานะ | วิธีใช้                                                                                                             |
| ------------------- | ----- | ---------------------------------------------------------------------------------------------------------------- |
| Windows 11          | รองรับ | ตัวติดตั้งจาก [Releases](https://github.com/patkam/pastevia/releases)                                                |
| Web client (Chrome) | รองรับ | เฉพาะข้อความ ต้องตั้ง relay เอง: [relay/README.md](relay/README.md)                                                  |
| macOS               | ทดลอง | ไฟล์ .dmg จาก [Releases](https://github.com/patkam/pastevia/releases) ลองจับคู่กับ Windows บน Mac จริงหนึ่งเครื่องแล้ว      |
| Android             | ทดลอง | ไฟล์ .apk จาก [Releases](https://github.com/patkam/pastevia/releases) ลองบน emulator เท่านั้น ไม่รับประกันการซิงก์เบื้องหลัง |
| Linux               | ทดลอง | build เอง ผ่านการทดสอบอัตโนมัติเท่านั้น                                                                                 |
| iOS                 | ทดลอง | build เอง ไม่รับประกันการซิงก์เบื้องหลัง                                                                                 |

ข้อความที่ได้รับจะไม่ถูกเก็บลงดิสก์จนกว่าคุณเปิดเอง เมื่อเปิดแล้วเก็บแบบเข้ารหัส สูงสุด 50 รายการ 1, 7 หรือ 30 วัน

## ติดตั้ง (Windows 11)

1. ดาวน์โหลด `Pastevia_1.0.0_x64-setup.exe` จาก [Releases](https://github.com/patkam/pastevia/releases)
2. ตรวจว่าไฟล์ build จาก repo นี้จริง ด้วย [GitHub CLI](https://cli.github.com) ที่ล็อกอินแล้ว:

   ```powershell
   gh attestation verify .\Pastevia_1.0.0_x64-setup.exe --repo patkam/pastevia --signer-workflow patkam/pastevia/.github/workflows/release.yml --source-ref refs/tags/v1.0.0
   ```

   ถ้าไม่มีบัญชี GitHub ให้เทียบ checksum กับ `SHA256SUMS.txt` ในหน้าเดียวกัน:

   ```powershell
   Get-FileHash -Algorithm SHA256 .\Pastevia_1.0.0_x64-setup.exe
   ```

   checksum ตรวจได้แค่ว่าไฟล์ดาวน์โหลดมาไม่เสียหาย ตรวจไม่ได้ว่าไฟล์ถูกสลับ เพราะผู้ที่สลับไฟล์ติดตั้งสลับ `SHA256SUMS.txt` ไปพร้อมกันได้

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
- `src-web/` — เว็บไซต์ของโปรเจกต์ (static): [src-web/README.md](src-web/README.md)
- `src-core/` — ส่วนหลัง Rust ของ Tauri (หน้าต่าง, API ระบบ เช่นคลิปบอร์ด, config และสิทธิ์ IPC)
- `relay/` — relay ภาษา Go สำหรับส่งข้ามเครือข่าย วิธี deploy เอง: [relay/README.md](relay/README.md)
- [docs/desktop-updates.md](docs/desktop-updates.md) — อัปเดตจากในแอป และกุญแจเซ็นอัปเดต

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

## ร่วมพัฒนา

อ่าน [CONTRIBUTING.md](CONTRIBUTING.md) มีวิธี build ตัวติดตั้งของรุ่นที่ปล่อยและขั้นตอนออกรุ่นด้วย

## สัญญาอนุญาต

[MIT](LICENSE) ส่วนฟอนต์ Kanit ใช้ [SIL Open Font License 1.1](https://openfontlicense.org)

## Pre-commit hook

`pnpm install` ตั้งค่า `core.hooksPath` เป็น `.githooks` ให้อัตโนมัติ ทุก commit จะรันคำสั่งตรวจทั้งหมดข้างบน (ยกเว้น `vite build`) ถ้ามีข้อใดไม่ผ่าน commit จะถูกยกเลิก hook ตรวจไฟล์ใน working tree ไม่ใช่เฉพาะส่วนที่ stage ไว้ ให้ stage ไฟล์ที่แก้ทั้งหมดก่อน commit
