---

title: ติดตั้ง
summary: ติดตั้งบน Windows 11, macOS และ Android และตรวจไฟล์ก่อนติดตั้ง
---

มีไฟล์สำหรับ Windows 11, macOS และ Android ใน[หน้าดาวน์โหลด](/download/) รุ่นบน macOS และ Android ยังเป็นรุ่นทดลอง ส่วน Linux และ iOS ต้อง build เอง

## Windows 11 {#windows}

1. ดาวน์โหลด `Pastevia_{{version}}_x64-setup.exe` จาก[หน้าดาวน์โหลด](/download/)
2. [ตรวจไฟล์](#verify)ว่ามาจาก repo ของ Pastevia จริง
3. รันตัวติดตั้งแล้วยอมให้สิทธิ์ผู้ดูแล (UAC) เพราะตัวติดตั้งติดตั้งให้ทุกผู้ใช้ในเครื่อง
4. ตั้งเครือข่ายบ้านเป็น Private ใน Windows

ตัวติดตั้งยังไม่ได้เซ็นรหัส Windows SmartScreen จึงอาจเตือน ถ้าตรวจไฟล์แล้วยังไม่แน่ใจ อย่าติดตั้ง

### พอร์ตที่ตัวติดตั้งเปิด {#ports}

ตัวติดตั้งเพิ่มกฎ Windows Firewall ขาเข้าให้ `pastevia.exe` เฉพาะเครือข่าย Private

| พอร์ต      | ใช้ทำอะไร                 |
| --------- | ------------------------ |
| TCP 47321 | รับข้อความ                 |
| TCP 47322 | จับคู่อุปกรณ์                 |
| UDP 5353  | ค้นหาอุปกรณ์ในวง LAN (mDNS) |

บนเครือข่าย Public หรือ Domain เครื่องอื่นจะต่อเข้ามาไม่ได้ เครื่องที่เข้าโดเมนขององค์กรต้องให้ผู้ดูแลเพิ่มกฎเอง

## ตรวจไฟล์ก่อนติดตั้ง {#verify}

วิธีที่แนะนำใช้ [GitHub CLI](https://cli.github.com) ที่ล็อกอินแล้ว คำสั่งนี้ตรวจว่าไฟล์ถูก build จาก repo ของ Pastevia:

```powershell
gh attestation verify .\Pastevia_{{version}}_x64-setup.exe --repo patkam/pastevia --signer-workflow patkam/pastevia/.github/workflows/release.yml --source-ref refs/tags/v{{version}}
```

ถ้าไม่มีบัญชี GitHub ให้เทียบค่าที่ได้กับ SHA-256 ใน[หน้าดาวน์โหลด](/download/):

```powershell
Get-FileHash -Algorithm SHA256 .\Pastevia_{{version}}_x64-setup.exe
```

checksum บอกได้แค่ว่าไฟล์ดาวน์โหลดมาไม่เสียหาย ถ้ามีคนสลับทั้งไฟล์และ checksum จะตรวจไม่พบ ส่วน attestation บอกว่าไฟล์มาจากไหน แต่ไม่ได้รับรองว่าโค้ดปลอดภัย

## macOS {#macos}

1. ดาวน์โหลด `Pastevia_{{version}}_universal.dmg` จาก[หน้าดาวน์โหลด](/download/) ใช้ได้ทั้ง Mac ชิป Apple และ Intel
2. เปิดไฟล์แล้วลาก Pastevia ไปที่ Applications
3. เปิด Pastevia ครั้งแรก macOS จะไม่ยอมเปิด เพราะแอปยังไม่ได้เซ็นด้วยใบรับรองของ Apple
4. ถ้าตรวจไฟล์แล้วและมั่นใจ ไปที่ System Settings > Privacy & Security แล้วกด Open Anyway

## Android {#android}

1. ดาวน์โหลด `Pastevia_{{version}}_arm64.apk` จาก[หน้าดาวน์โหลด](/download/) ใช้กับมือถือ arm64
2. เปิดไฟล์แล้วอนุญาตให้ติดตั้งจากแหล่งนี้ แอปไม่ได้มาจาก Play Store มือถือจึงถามก่อน

บางเครื่องอาจต้องติดตั้งผ่าน adb เพราะ Google เริ่มตรวจตัวตนผู้พัฒนาแล้ว

## Linux และ iOS {#other-platforms}

ยังไม่มีไฟล์ให้ดาวน์โหลด ถ้าอยากลอง ต้อง build จากซอร์สโค้ดเอง เริ่มจาก [README](repo:README.md) และอ่าน[ข้อจำกัดรายแพลตฟอร์ม](/docs/platform-limits/)ก่อน

## เว็บเบราว์เซอร์ {#web}

web client ส่งและรับได้เฉพาะข้อความ และต้องมี relay ที่คุณตั้งเอง ดู[ตั้ง relay เอง](/docs/self-host-relay/)

## อัปเดตและถอนการติดตั้ง {#uninstall}

เมื่อมีรุ่นใหม่ ไปที่ตั้งค่าแล้วกด **อัปเดตและเปิดใหม่** แอปดาวน์โหลด ติดตั้ง แล้วเปิดใหม่เอง ใช้ได้บน Windows และบน Mac ที่ย้ายแอปไปไว้ใน Applications แล้ว ปกติแอปถาม GitHub ว่ามีรุ่นใหม่ไหมเมื่อเปิดและทุก 24 ชั่วโมง ปิดได้ที่ **ตรวจหาเวอร์ชันใหม่ให้อัตโนมัติ** รุ่นที่ออกแล้วอยู่ใน[บันทึกการเปลี่ยนแปลง](/changelog/)

ถอนได้จาก Settings > Apps กฎ firewall ทั้งสามจะถูกลบไปด้วย แต่ข้อมูลของแอปอาจยังอยู่ในเครื่อง ก่อนถอนให้[ล้างข้อมูล](/docs/data/#erase)
