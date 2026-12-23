# เว็บไซต์ Pastevia

เว็บ static ภาษาไทย (`/`) และอังกฤษ (`/en/`) ไม่มีเซิร์ฟเวอร์ ไม่มี cookie, analytics หรือตัวติดตาม และไม่โหลดอะไรจากโดเมนอื่น

## คำสั่ง

รันที่ root ของ repo:

```sh
pnpm install
pnpm --filter pastevia-site dev
pnpm --filter pastevia-site build
pnpm --filter pastevia-site preview
pnpm --filter pastevia-site releases
```

`pnpm lint` และ `pnpm test` ที่ root ตรวจเว็บไซต์นี้ด้วย

## เนื้อหา

- เอกสาร, FAQ, หน้าความปลอดภัย และหน้าโอเพนซอร์สอยู่ใน `content/th` และ `content/en` แก้สองภาษาพร้อมกัน
- ข้อความของหน้าแรก หน้าดาวน์โหลด และเมนูอยู่ใน `src/text.ts`
- คู่มือ relay ภาษาไทยดึงจาก `relay/README.md` ตอน build ฉบับอังกฤษอยู่ใน `content/en/docs/self-host-relay.md`
- ลิงก์ที่ขึ้นต้นด้วย `repo:` ชี้ไปไฟล์ใน repo ส่วน `{{version}}` คือเวอร์ชันใน `package.json` ที่ root
- เทสต์เทียบคำสั่ง พอร์ต ขนาดสูงสุด และชื่อปุ่มกับโค้ดจริง และตรวจทุกลิงก์
- เมื่อแก้หน้าความปลอดภัย ให้แก้ `updated` และให้คนทานข้อความก่อน merge

## ข้อมูลรุ่น

ตอน build เว็บดึงรุ่นที่เผยแพร่แล้วจาก GitHub Releases ถ้าดึงไม่ได้จะใช้ `releases.json` ถ้า checksum ไม่ตรงกับ `SHA256SUMS.txt` build จะล้ม

หลังกด Publish รุ่นใหม่ ให้รัน `pnpm --filter pastevia-site releases` แล้ว commit `releases.json` เพื่อให้เว็บ build ใหม่พร้อมข้อมูลรุ่นนั้น

## ขึ้น Vercel

`vercel.json` ที่ root ตั้งคำสั่ง build, โฟลเดอร์ผลลัพธ์ และ security headers ไว้แล้ว import repo นี้ใน Vercel โดยให้ Root Directory เป็น root ของ repo แล้วกด Deploy ไม่ต้องตั้ง environment variable
