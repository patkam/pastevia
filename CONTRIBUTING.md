# ร่วมพัฒนา Pastevia

แจ้งปัญหาหรือเสนอความคิดผ่าน [issue](https://github.com/patkam/pastevia/issues/new/choose) ช่องโหว่ความปลอดภัยให้แจ้งแบบส่วนตัวตาม [SECURITY.md](SECURITY.md)

## เริ่มต้น

1. ติดตั้งเครื่องมือตาม [README](README.md#ข้อกำหนดเบื้องต้น-windows-11)
2. รัน `pnpm install` คำสั่งนี้ตั้ง pre-commit hook ให้ด้วย
3. รัน `pnpm tauri dev`
4. ก่อนแก้เรื่องใหญ่ ให้เปิด issue คุยกันก่อน แล้วอ่านข้อตกลงด้านความปลอดภัยใน [docs/adr](docs/adr)

## กติกาของโค้ด

ฉบับเต็มอยู่ใน [AGENTS.md](AGENTS.md) ข้อที่พลาดบ่อย:

- ไม่เขียน comment ในโค้ดและไฟล์ตั้งค่า ให้ชื่อและเทสต์อธิบายแทน
- ทุกการแก้พฤติกรรมต้องมีเทสต์ coverage ต้องไม่ต่ำกว่า 95% ทั้งสามส่วน
- ห้าม log เนื้อหาคลิปบอร์ด กุญแจ หรือรหัสจับคู่
- ห้ามเขียนว่าใช้ได้บนแพลตฟอร์มที่ยังไม่ได้ลองจริง

## ตรวจก่อนส่ง

รันคำสั่งใน [AGENTS.md](AGENTS.md#คำสั่งตรวจสอบ) ให้ผ่าน แล้วเปิด pull request เข้า `main` พร้อมบอกว่าทดสอบอะไร บนระบบไหน และอะไรที่ยังไม่ได้ทดสอบ

## Build ตัวติดตั้งของรุ่นที่ปล่อย

ใช้เครื่องมือเวอร์ชันเดียวกับ [release.yml](.github/workflows/release.yml) บน Windows 11:

| เครื่องมือ | เวอร์ชัน                                 |
| ------- | -------------------------------------- |
| Rust    | `1.100.0`                              |
| Node.js | `26.13.0`                              |
| pnpm    | ตาม `packageManager` ใน `package.json` |

```powershell
rustup toolchain install 1.100.0 --profile minimal
git switch --detach v1.0.0
$env:RUSTUP_TOOLCHAIN = "1.100.0"
pnpm install --frozen-lockfile
pnpm tauri build --bundles nsis -- --locked
```

ตัวติดตั้งอยู่ใน `src-core/target/release/bundle/nsis/`

วิธีนี้ใช้ source, lock file, Rust, Node และ pnpm ชุดเดียวกับรุ่นที่ปล่อย แต่ไม่รับประกันว่าไฟล์จะตรงกันทุก byte เพราะ MSVC, Windows SDK และ path ของเครื่องต่างกันได้ ถ้าต้องการรู้ว่าไฟล์ที่ดาวน์โหลดมาจาก repo นี้จริง ให้ใช้ `gh attestation verify` ตาม [README](README.md#ติดตั้ง-windows-11)

## ปล่อยรุ่นใหม่ (ผู้ดูแล)

1. แก้เวอร์ชันใน `package.json`, `src-core/tauri.conf.json` และ `src-core/Cargo.toml` ให้ตรงกัน แล้วรัน `cargo test` เพื่ออัปเดต `Cargo.lock` และแก้เลขรุ่นใน `README.md`, `SECURITY.md`, ไฟล์นี้ และ `.github/ISSUE_TEMPLATE/bug_report.yml`
2. เขียน `docs/releases/<เวอร์ชัน>.md` บอกสถานะแต่ละแพลตฟอร์มและข้อจำกัดตามหลักฐานใน `docs/verification`
3. merge เข้า `main` แล้วรอให้ทุก workflow ผ่าน
4. push tag `v<เวอร์ชัน>` workflow `release` จะรันเทสต์และ build ตัวติดตั้ง แล้วหยุดรอที่ job `sign` ตรวจว่า tag ชี้ commit ที่ตั้งใจ แล้วกด Review deployments > Approve จากนั้น workflow จะเซ็นไฟล์และสร้าง release แบบ draft
5. ดาวน์โหลดไฟล์จาก draft ตรวจ attestation ติดตั้ง และลองจับคู่จริง
6. กด Publish ถ้า workflow ล้มเพราะเครือข่ายและยังไม่มี draft ให้รัน job ที่ล้มใหม่ ถ้าตัวแอปไม่ผ่าน ให้ลบ draft แล้วออกเวอร์ชันใหม่ อย่าย้าย tag เดิม
