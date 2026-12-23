# Pastevia account server (self-hosted)

เซิร์ฟเวอร์นี้ให้ผู้ใช้ลงชื่อเข้าใช้ด้วย Google เก็บรายชื่ออุปกรณ์ของแต่ละบัญชี และเขียนรายชื่อที่อนุญาตให้ [relay](../relay/README.md) ใช้ Pastevia ใช้งานได้โดยไม่มีเซิร์ฟเวอร์นี้

สิ่งที่เซิร์ฟเวอร์ทำไม่ได้: อ่านเนื้อหาคลิปบอร์ด และทำให้อุปกรณ์หนึ่งไว้ใจอีกอุปกรณ์หนึ่ง เครื่องใหม่ต้องได้รับอนุมัติด้วยรหัสบนเครื่องที่อยู่ในบัญชีแล้วเสมอ ผู้ดูแลเซิร์ฟเวอร์ถอดอุปกรณ์ออกจากการส่งผ่าน relay ได้เท่านั้น

สิ่งที่เซิร์ฟเวอร์เก็บใน SQLite:

- `sub` ของบัญชี Google (ตัวเลขประจำบัญชี ไม่ใช่อีเมล) และวันที่สร้าง
- fingerprint และชื่อของแต่ละอุปกรณ์ เวลาที่เพิ่ม และวันที่ใช้ล่าสุด
- การลงชื่อเข้าใช้ที่ยังไม่เสร็จ ลบเมื่อครบ 5 นาที

เซิร์ฟเวอร์ไม่เก็บและไม่ log อีเมล IP หรือเนื้อหา บัญชีที่ไม่มีอุปกรณ์เหลือจะถูกลบทันที

## 1. สร้าง OAuth client ที่ Google

1. เปิด Google Cloud Console ส่วน Google Auth Platform ตั้งชื่อแอป โดเมน และลิงก์ประกาศความเป็นส่วนตัว
2. สร้าง OAuth client ชนิด Web application
3. ใส่ Authorized redirect URI เป็น `https://<โดเมน>/v1/oidc/callback`
4. ดาวน์โหลดไฟล์ JSON ของ client เก็บเป็น `config/google.json`

เซิร์ฟเวอร์ขอ scope `openid` เท่านั้น จึงไม่ได้รับอีเมลหรือชื่อจาก Google

## 2. เตรียมไฟล์

```sh
mkdir -p ~/pastevia-server/config ~/pastevia-server/data ~/pastevia-server/shared
cd ~/pastevia-server
```

ใส่ไฟล์ลงใน `config/`:

- `server.crt` และ `server.key` ใบรับรองสาธารณะของโดเมน (เช่นจาก Let's Encrypt) เมื่อต่ออายุแล้วต้อง restart เซิร์ฟเวอร์
- `google.json` จากขั้นที่ 1

```sh
chmod 600 config/server.key config/google.json
sudo chown -R 65532:65532 config data shared
```

ห้าม commit `server.key` และ `google.json` และห้ามใส่ใน image

## 3. สร้าง image และรัน

```sh
docker build -t pastevia-server <repo>/src-server
docker run -d --name pastevia-server --restart unless-stopped \
  -p 443:8443 -p 47402:47402 \
  -v "$PWD/config:/config:ro" -v "$PWD/data:/data" -v "$PWD/shared:/shared" pastevia-server \
  -web :8443 -api :47402 -health 127.0.0.1:47403 -origin https://<โดเมน> \
  -cert /config/server.crt -key /config/server.key -google /config/google.json \
  -db /data/server.db -allow /shared/allow.txt \
  -relay-addr <โดเมนของ relay>:47400 -relay-pin <pin ของ relay>
```

เปิด TCP 443 และ 47402 ขาเข้า ห้ามวาง proxy ที่ถอด TLS ไว้หน้าพอร์ตใด เพราะพอร์ต 47402 ใช้ใบรับรองของอุปกรณ์ยืนยันตัวตน

## 4. ให้ relay ใช้รายชื่อเดียวกัน

รัน relay ตาม [คู่มือของ relay](../relay/README.md) โดยเพิ่ม volume และเปลี่ยนที่อยู่ของ `-allow` ให้ mount ทั้งโฟลเดอร์ `shared` ห้าม mount เฉพาะไฟล์ เพราะเซิร์ฟเวอร์เปลี่ยนไฟล์ด้วยการ rename:

```sh
docker run -d --name pastevia-relay --restart unless-stopped -p 47400:47400 \
  -v "$HOME/pastevia-relay/config:/config:ro" -v "$HOME/pastevia-server/shared:/shared:ro" pastevia-relay \
  -cert /config/relay.crt -key /config/relay.key -allow /shared/allow.txt -health 127.0.0.1:47401
```

เริ่มเซิร์ฟเวอร์ก่อน relay ครั้งแรก เพราะ relay ไม่เริ่มถ้ายังไม่มีไฟล์ หลังจากนั้น relay ใช้รายชื่อใหม่ภายใน 5 วินาที

## ตัวเลือก

| ตัวเลือก        | ค่าเริ่มต้น  | ความหมาย                                         |
| ------------- | -------- | ------------------------------------------------ |
| `-web`        | `:443`   | ที่อยู่ที่เบราว์เซอร์ใช้ลงชื่อเข้าใช้                         |
| `-api`        | `:47402` | ที่อยู่ที่แอปใช้ ต้องมีใบรับรองของอุปกรณ์                    |
| `-origin`     | (ต้องใส่)  | origin สาธารณะของ `-web` เช่น `https://a.example` |
| `-cert`       | (ต้องใส่)  | ใบรับรองสาธารณะ PEM                               |
| `-key`        | (ต้องใส่)  | กุญแจส่วนตัว PEM                                    |
| `-google`     | (ต้องใส่)  | ไฟล์ client ที่ดาวน์โหลดจาก Google                   |
| `-db`         | (ต้องใส่)  | ไฟล์ SQLite                                       |
| `-allow`      | (ต้องใส่)  | ไฟล์รายชื่อที่เขียนให้ relay                            |
| `-relay-addr` | (ต้องใส่)  | ที่อยู่ relay ที่บอกให้แอป                              |
| `-relay-pin`  | (ต้องใส่)  | pin ของ relay (hex 64 ตัว)                        |
| `-health`     | ปิด       | ที่อยู่ของ HTTP health (`GET /healthz`)              |
| `-probe`      | -        | เรียก URL health หนึ่งครั้ง ออกด้วย 0 ถ้าได้ 200         |

## ข้อจำกัด

- รันได้ครั้งละหนึ่งตัวต่อฐานข้อมูลหนึ่งไฟล์
- บัญชีหนึ่งมีได้ 16 อุปกรณ์
- เริ่มลงชื่อเข้าใช้ได้ติดกัน 10 ครั้งต่อ IP ต้นทาง แล้วเพิ่มได้หนึ่งครั้งทุก 30 วินาที IP อยู่ในหน่วยความจำเท่านั้น
- สำรองข้อมูลด้วยการหยุดเซิร์ฟเวอร์แล้วคัดลอกโฟลเดอร์ `data` ข้อมูลที่ลบแล้วยังอยู่ในไฟล์สำรองเก่า
