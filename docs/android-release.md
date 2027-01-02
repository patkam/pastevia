# ไฟล์ APK ใน release

workflow `release` สร้าง `Pastevia_<รุ่น>_arm64.apk` เซ็นด้วยกุญแจของ Pastevia แล้วแนบไปกับ release แบบ draft ถ้ายังไม่ได้ใส่กุญแจใน GitHub workflow จะขึ้นคำเตือนและออก release โดยไม่มี APK

แอปบน Android แจ้งรุ่นใหม่เมื่อ release ที่เผยแพร่แล้วมีไฟล์ `.apk` และเลขรุ่นสูงกว่ารุ่นที่ลงไว้

## สร้างกุญแจ (ทำครั้งเดียว)

ต้องมี `keytool` ซึ่งมากับ JDK หรือ Android Studio และ [GitHub CLI](https://cli.github.com) ที่ล็อกอินแล้ว ทำใน PowerShell

1. สร้างกุญแจ แล้วตั้งรหัสผ่านเมื่อโปรแกรมถาม

   ```powershell
   $key = "$HOME\pastevia-android.p12"
   keytool -genkeypair -keystore $key -storetype PKCS12 -alias pastevia -keyalg RSA -keysize 4096 -validity 10000 -dname "CN=Pastevia"
   ```

2. ใส่กุญแจและรหัสผ่านใน environment `release` ของ GitHub คำสั่งที่สองจะถามรหัสผ่านจากข้อ 1

   ```powershell
   [Convert]::ToBase64String([IO.File]::ReadAllBytes($key)) | gh secret set ANDROID_KEYSTORE --env release --repo patkam/pastevia
   gh secret set ANDROID_KEYSTORE_PASSWORD --env release --repo patkam/pastevia
   ```

3. เก็บสำเนาไฟล์ `.p12` และรหัสผ่านไว้นอกเครื่องนี้ และอย่า commit

ถ้ากุญแจหายหรือเปลี่ยนกุญแจ Android จะไม่ยอมให้ลงรุ่นใหม่ทับรุ่นเดิม ผู้ใช้ต้องถอนแอปก่อน ข้อมูลและการจับคู่จะหายไป และอ่านกุญแจกลับจาก GitHub ไม่ได้

## ลงทะเบียนกับ Google

ตั้งแต่ 30 กันยายน 2026 [Google เริ่มใช้การยืนยันตัวนักพัฒนาในไทย](https://developer.android.com/blog/posts/android-developer-verification-building-a-safer-ecosystem-together) แอปที่ไม่ได้ลงทะเบียนยังลงได้ผ่าน adb หรือขั้นตอนพิเศษที่ Google เตรียมไว้ ถ้าจะแจก APK ให้คนอื่น ควรลงทะเบียนใน Android Developer Console ด้วยชื่อแพ็กเกจ `com.pastevia.app` และ SHA-256 ของใบรับรอง ดูค่านี้ได้จาก

```powershell
keytool -list -v -keystore $key -alias pastevia
```

บัญชีแบบจำกัดไม่มีค่าธรรมเนียมและแจกได้ไม่เกิน 20 เครื่อง

## ก่อนเผยแพร่ release ที่มี APK

- ติดตั้ง APK จาก draft บนมือถือจริง แล้วทำตามข้อ 2 ใน [OWNER-CHECKLIST](verification/OWNER-CHECKLIST.md)
- แก้ข้อความของ Android ใน `src-web/src/text.ts` และ `src-web/content/*/docs/install.md` ที่ยังบอกว่าไม่มีไฟล์ให้ดาวน์โหลด
