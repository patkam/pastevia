# Pastevia relay (self-hosted)

relay ส่งต่อข้อมูลระหว่างอุปกรณ์ Pastevia ที่จับคู่กันแล้วแต่อยู่คนละเครือข่าย แอปลองส่งผ่าน LAN ก่อน ถ้าไม่ได้จึงส่งผ่าน relay

สิ่งที่ relay เห็น: device id ของอุปกรณ์ที่ต่อเข้ามา, อุปกรณ์ไหนคุยกับอุปกรณ์ไหน และเวลา relay ไม่เห็นเนื้อหาข้อความหรือรูป เพราะแอปเข้ารหัสปลายทางถึงปลายทาง (PV-27)

คำสั่งด้านล่างเขียนสำหรับ Docker บนเครื่อง Linux ใช้กับ Podman ได้ตามที่เขียน ยกเว้นจุดที่ระบุไว้ในหัวข้อ Podman ทุกคำสั่งรันในโฟลเดอร์ `~/pastevia-relay` ซึ่งอยู่นอก repo เพื่อไม่ให้กุญแจส่วนตัวหลุดเข้า git ส่วน `<repo>` คือที่อยู่ของ repo Pastevia บนเครื่อง

## 1. สร้างใบรับรองของ relay

```sh
mkdir -p ~/pastevia-relay/config
cd ~/pastevia-relay
openssl ecparam -name prime256v1 -genkey -noout -out config/relay.key
openssl req -x509 -new -key config/relay.key -out config/relay.crt -days 3650 -subj "/CN=pastevia-relay"
: > config/allow.txt
```

คอนเทนเนอร์รันด้วย uid 65532 ไฟล์ทั้งสามต้องอ่านได้โดย uid นี้:

```sh
chmod 600 config/relay.key
chmod 644 config/relay.crt config/allow.txt
sudo chown 65532:65532 config/relay.key config/relay.crt config/allow.txt
```

เก็บ `relay.key` เป็นความลับ ห้าม commit และห้ามใส่ใน image (image นี้ไม่คัดลอกไฟล์ใดนอกจากซอร์ส Go)

## 2. สร้าง image

```sh
docker build -t pastevia-relay <repo>/relay
```

## 3. รัน

```sh
docker run -d --name pastevia-relay --restart unless-stopped -p 47400:47400 -v "$PWD/config:/config:ro" pastevia-relay
```

เปิด TCP 47400 ขาเข้าที่ firewall ของเครื่อง

`allow.txt` ที่ว่างอยู่ทำให้ relay ปฏิเสธทุกอุปกรณ์ ขั้นถัดไปจะเพิ่มอุปกรณ์ของคุณ

## 4. ตั้งค่าในแอป

ดู pin ของ relay จาก log บรรทัด `listening` ช่อง `pin`:

```sh
docker logs pastevia-relay 2>&1 | grep listening
```

ค่าเดียวกันคำนวณได้จาก `openssl x509 -in config/relay.crt -outform der | sha256sum`

ในแอปทุกเครื่อง เปิด Settings ส่วน relay ใส่ที่อยู่ `<host>:47400` และ pin แล้วบันทึก

## 5. อนุญาตอุปกรณ์

อุปกรณ์ที่ยังไม่อยู่ในรายการจะถูกปฏิเสธ และ relay เขียน id เต็มไว้ใน log:

```sh
docker logs pastevia-relay 2>&1 | grep not-allowed
```

คัดค่า `device` (64 ตัวอักษร hex) ลง `config/allow.txt` บรรทัดละหนึ่งเครื่อง ข้อความหลัง id ใช้เป็นชื่อเครื่องได้:

```text
3f0c...e19a laptop
9b42...07d1 phone
```

ไฟล์เป็นของ uid 65532 แล้ว จึงต้องแก้ด้วย `sudo` เช่น `sudo nano config/allow.txt` relay ตรวจไฟล์ทุก 5 วินาทีและใช้รายชื่อใหม่เองโดยไม่ต้อง restart เครื่องที่ถูกลบออกจะถูกตัดการเชื่อมต่อทันทีที่อ่านไฟล์ใหม่

ถ้าไฟล์อ่านไม่ได้หรือมีบรรทัดที่ไม่ใช่ id ตอนเริ่ม relay จะไม่เริ่มและบอกเลขบรรทัดใน `docker logs` ถ้าเกิดระหว่างทำงาน relay จะใช้รายชื่อเดิมต่อและเขียน `allow-kept` ใน log

ถ้าใช้คู่กับ[เซิร์ฟเวอร์บัญชี](../src-server/README.md) เซิร์ฟเวอร์เป็นผู้เขียนไฟล์นี้ ห้ามแก้ด้วยมือเพราะจะถูกเขียนทับ

## 6. ตรวจสถานะ

```sh
docker inspect --format '{{.State.Health.Status}}' pastevia-relay
```

ควรได้ `healthy` ภายในราว 30 วินาทีหลังเริ่ม health check ใช้ HTTP บน `127.0.0.1:47401` ภายในคอนเทนเนอร์ ไม่ต้องเปิดพอร์ตนี้ออกนอกเครื่อง

## ตัวเลือก

ใส่ตัวเลือกต่อท้ายชื่อ image จะแทนที่ค่าเริ่มต้นทั้งชุด จึงต้องใส่ `-cert -key -allow -health` ด้วย:

```sh
docker run -d --name pastevia-relay -p 47400:47400 -v "$PWD/config:/config:ro" pastevia-relay \
  -cert /config/relay.crt -key /config/relay.key -allow /config/allow.txt -health 127.0.0.1:47401 -max-per-ip 4
```

| ตัวเลือก        | ค่าเริ่มต้น                         | ความหมาย                                                                                   |
| ------------- | ------------------------------- | ------------------------------------------------------------------------------------------ |
| `-addr`       | `:47400`                        | ที่อยู่ที่รับการเชื่อมต่อ                                                                            |
| `-cert`       | (ต้องใส่)                         | ใบรับรอง PEM ของ relay                                                                      |
| `-key`        | (ต้องใส่)                         | กุญแจส่วนตัว PEM ของ relay                                                                    |
| `-allow`      | `/config/allow.txt` ใน image    | ไฟล์รายชื่อ device id ที่อนุญาต ไม่ใส่ = ทุกเครื่องต่อได้                                               |
| `-max-conns`  | `1024`                          | จำนวนการเชื่อมต่อรวมสูงสุด                                                                      |
| `-max-per-ip` | `16`                            | จำนวนการเชื่อมต่อสูงสุดต่อ IP ต้นทาง (IPv6 นับต่อ /64 และทั้ง /48 รวมกันได้ไม่เกินหนึ่งในสี่ของ `-max-conns`) |
| `-rate`       | `2097152`                       | ไบต์ต่อวินาทีต่อการเชื่อมต่อ                                                                       |
| `-burst`      | `4194304`                       | ไบต์ที่ส่งรวดเดียวได้ก่อนถูกจำกัดความเร็ว                                                            |
| `-health`     | ปิด (`127.0.0.1:47401` ใน image) | ที่อยู่ของ HTTP health (`GET /healthz`)                                                        |
| `-probe`      | -                               | เรียก URL health หนึ่งครั้ง ออกด้วย 0 ถ้าได้ 200                                                   |

ตัวเลขทุกตัวต้องเป็นจำนวนเต็มบวก

### หน้าเว็บสำหรับเบราว์เซอร์ (ไม่บังคับ)

เปิดด้วย `-web` และต้องใส่อีกสี่ตัวให้ครบ ขาดตัวใดตัวหนึ่ง หรือใส่ตัวใดโดยไม่มี `-web` relay จะหยุดตอนเริ่ม (exit 2):

| ตัวเลือก        | ความหมาย                                                    |
| ------------- | ----------------------------------------------------------- |
| `-web`        | ที่อยู่ของ HTTPS listener เช่น `:443`                            |
| `-web-cert`   | ใบรับรอง PEM ที่เบราว์เซอร์เชื่อถือ (ไม่ใช่ใบรับรองของพอร์ต 47400)      |
| `-web-key`    | กุญแจส่วนตัว PEM ของใบรับรองนั้น                                  |
| `-web-root`   | โฟลเดอร์ของไฟล์ web client ที่ build แล้ว                        |
| `-web-origin` | origin ของหน้าเว็บ เช่น `https://relay.example` ไม่มี path ต่อท้าย |

- `-web-root` ต้องมีแต่ไฟล์ที่ build แล้วเท่านั้น ทุกไฟล์ในนั้นใช้ origin เดียวกัน จึงเข้าถึงกุญแจอุปกรณ์ที่เบราว์เซอร์เก็บไว้ได้
- ห้ามวาง listener นี้หลัง proxy ที่ถอด TLS เพราะ proxy นั้นจะแก้ไฟล์หน้าเว็บได้ และใครคุมไฟล์ก็คุม web client
- เบราว์เซอร์ต่อเข้ามาที่ `/v1/ws` และต้องผ่าน allow-list เหมือนอุปกรณ์อื่น ใช้เพดานการเชื่อมต่อ ความเร็ว และเวลาว่างชุดเดียวกับพอร์ต 47400
- หน้าเว็บส่ง `Strict-Transport-Security` อายุ 30 วัน เบราว์เซอร์ที่เคยเปิดจะใช้ HTTPS กับ host นี้เท่านั้นจนครบอายุ
- build ไฟล์ web client ด้วย `pnpm build:web` ที่ root ของ repo แล้วใช้โฟลเดอร์ `dist-web/` เป็น `-web-root`
- เปิดหน้าเว็บครั้งแรก หน้าเว็บจะแสดง device id ของเบราว์เซอร์ (64 hex) ให้เพิ่มลงใน `allow.txt` รอราว 5 วินาที แล้วกด "จับคู่เว็บเบราว์เซอร์" ในแอปเดสก์ท็อป แล้วพิมพ์รหัสที่แอปแสดงลงในหน้าเว็บ
- ความเสี่ยงที่ยอมรับ: ใครคุมไฟล์ที่ relay เสิร์ฟ ก็อ่านข้อความทุกข้อความและกุญแจของเบราว์เซอร์ได้ การเข้ารหัสต้นทางถึงปลายทางกัน relay ที่แค่ส่งต่อข้อมูล แต่กัน relay ที่ถูกแก้ไฟล์ใน `-web-root` ไม่ได้
- ห้องจับคู่ (room) อยู่ได้ไม่เกิน 2 นาที ส่งข้อมูลผ่านห้องได้รวมไม่เกิน 64 KiB อุปกรณ์หนึ่งเปิดห้องได้ทีละห้อง และ relay ตัดการเชื่อมต่อที่เข้าห้องผิดหรือเปิดห้องด้วยรหัสที่เครื่องอื่นใช้อยู่รวม 3 ครั้ง

## Podman

- สร้าง image ด้วย `podman build --format docker -t pastevia-relay <repo>/relay` เพราะรูปแบบ OCI ทิ้ง `HEALTHCHECK`
- Podman แบบ rootless ด้วย `-p` ทำให้ทุก client ดูเหมือนมาจาก IP เดียว `-max-per-ip` จึงกลายเป็นเพดานของทั้ง relay ให้ใช้ `--network host` แทน `-p 47400:47400`
- Podman แบบ rootless เปลี่ยนเจ้าของไฟล์ด้วย `podman unshare chown 65532:65532 config/relay.key config/relay.crt config/allow.txt` แทน `sudo chown` และแก้ `allow.txt` ภายหลังด้วย `podman unshare` แทน `sudo` (เช่น `podman unshare nano config/allow.txt`)
- บนเครื่องที่เปิด SELinux ต่อท้าย volume ด้วย `:Z` (`-v "$PWD/config:/config:ro,Z"`)
- `podman healthcheck run pastevia-relay` สั่งตรวจสุขภาพทันที

## ข้อจำกัด

- ถ้า log มี `rejected` ที่ `reason` เป็น `accept` แปลว่าระบบรับการเชื่อมต่อใหม่ไม่ได้ชั่วคราว มักเพราะไฟล์ที่เปิดพร้อมกันเต็ม (`ulimit -n`) relay จะลองใหม่เอง
- ผู้ดูแล relay เห็น device id และเวลาที่อุปกรณ์คุยกัน แต่ไม่เห็นเนื้อหา
- relay ไม่เก็บข้อความไว้ส่งทีหลัง อุปกรณ์ที่ไม่ได้ต่อ relay อยู่จะไม่ได้รับสิ่งที่ส่งผ่าน relay
- ถ้าไม่ใส่ `-allow` ใครที่สร้างใบรับรอง P-256 ได้ก็ใช้ relay ส่งข้อมูลระหว่างเครื่องของตัวเองได้ จนถึงเพดานความเร็ว
