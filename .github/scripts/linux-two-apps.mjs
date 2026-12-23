import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { readFileSync } from "node:fs";
import { setTimeout as sleep } from "node:timers/promises";

const [app, work] = process.argv.slice(2);
const ELEMENT = "element-6066-11e4-a52e-4f735466cecf";
const THAI = "สวัสดี PV18-MARKER\nบรรทัดที่สอง https://example.com/?a=1 🙂";

async function until(what, probe, ms = 20_000) {
  const end = Date.now() + ms;
  let last;
  while (Date.now() < end) {
    try {
      const got = await probe();
      if (got) return got;
      last = undefined;
    } catch (e) {
      last = e;
    }
    await sleep(100);
  }
  throw new Error(`timed out: ${what}`, { cause: last });
}

class Device {
  constructor(name, ip) {
    this.name = name;
    this.ip = ip;
    this.display = readFileSync(`${work}/${name}/display`, "utf8").trim();
  }

  async call(method, path, body) {
    const res = await fetch(`http://${this.ip}:4444${path}`, {
      method,
      body: body && JSON.stringify(body),
    });
    const { value } = await res.json();
    if (!res.ok) throw new Error(`${this.name} ${path}: ${value.message}`);
    return value;
  }

  async open() {
    await until(`${this.name} driver`, () => this.call("GET", "/status"));
    const { sessionId } = await this.call("POST", "/session", {
      capabilities: {
        alwaysMatch: { "webkitgtk:browserOptions": { binary: app, args: [] } },
      },
    });
    this.session = `/session/${sessionId}`;
    await until(`${this.name} page`, () =>
      this.run("return !!document.querySelector('h1')"),
    );
  }

  async close() {
    await this.call("DELETE", this.session);
    await sleep(1500);
  }

  run(script, ...args) {
    return this.call("POST", `${this.session}/execute/sync`, { script, args });
  }

  text() {
    return this.run("return document.body.innerText");
  }

  sees(text, ms) {
    return until(
      `${this.name} sees ${text}`,
      async () => (await this.text()).includes(text),
      ms,
    );
  }

  press(label, ms) {
    return until(
      `${this.name} can press ${label}`,
      async () => {
        const xpath = `//button[not(@disabled) and (@aria-label=${JSON.stringify(label)} or (not(@aria-label) and normalize-space()=${JSON.stringify(label)}))]`;
        const found = await this.call("POST", `${this.session}/elements`, {
          using: "xpath",
          value: xpath,
        });
        if (found.length === 0) return false;
        await this.call(
          "POST",
          `${this.session}/element/${found[0][ELEMENT]}/click`,
          {},
        );
        return true;
      },
      ms,
    );
  }

  fill(selector, text) {
    return this.run(
      `const box = document.querySelector(arguments[0]);
       Object.getOwnPropertyDescriptor(Object.getPrototypeOf(box), "value").set.call(box, arguments[1]);
       box.dispatchEvent(new Event("input", { bubbles: true }));`,
      selector,
      text,
    );
  }

  type(text) {
    return this.fill("#clip-text", text);
  }

  received() {
    return this.run(
      `return [...document.querySelectorAll("[aria-labelledby=incoming-heading] li p.whitespace-pre-wrap")].map((p) => p.textContent)`,
    );
  }

  async setAuto(on) {
    await this.press("Send");
    await until(`${this.name} auto sync`, () =>
      this.run(
        `const box = document.querySelector("input[type=checkbox]");
         if (box.checked !== arguments[0]) box.click();
         return box.checked === arguments[0];`,
        on,
      ),
    );
  }

  clip(...args) {
    return [
      "ip",
      [
        "netns",
        "exec",
        `pv-${this.name}`,
        "env",
        `DISPLAY=${this.display}`,
        "xclip",
        "-selection",
        "clipboard",
        ...args,
      ],
    ];
  }

  clipboard() {
    try {
      return execFileSync(...this.clip("-o"), {
        encoding: "utf8",
        stdio: ["ignore", "pipe", "ignore"],
      });
    } catch {
      return null;
    }
  }

  copy(text) {
    const [cmd, args] = this.clip("-i");
    const child = spawn(cmd, args, { stdio: ["pipe", "ignore", "ignore"] });
    child.stdin.end(text);
  }

  link(state) {
    execFileSync("ip", ["-n", `pv-${this.name}`, "link", "set", "eth0", state]);
  }
}

const passed = (step, note = "") =>
  console.log(`ok ${step}${note && ` (${note})`}`);

const a = new Device("a", "10.47.0.1");
const b = new Device("b", "10.47.0.2");
assert.notEqual(a.display, b.display);
await Promise.all([a.open(), b.open()]);
for (const d of [a, b]) {
  assert(!(await d.text()).includes("key store"), `${d.name} key store`);
}
passed("start");

for (const d of [a, b]) {
  await d.press("Settings");
  await until(`${d.name} name field`, () =>
    d.run('return !!document.querySelector("#device-name")'),
  );
  await d.fill("#device-name", `PC-${d.name}`);
  await d.press("Save name");
  await d.sees("Name saved");
  await d.press("Devices");
}
await Promise.all([a.sees(b.ip, 30_000), b.sees(a.ip, 30_000)]);
passed("mdns");

await a.press("Wait for device");
await a.sees("Waiting for the other device");
await b.press(`Pair ${a.ip}:47321`);
const codeOf = (d) =>
  until(`${d.name} code`, () =>
    d.run(
      `return document.querySelector("output[aria-label='Pairing code']")?.textContent`,
    ),
  );
const codes = [await codeOf(a), await codeOf(b)];
assert.match(codes[0], /^\d{6}$/);
assert.equal(codes[0], codes[1]);
await Promise.all([a.press("Codes match"), b.press("Codes match")]);
await Promise.all([a.sees("Paired with PC-b"), b.sees("Paired with PC-a")]);
passed("pair");

async function manual(from, to, text) {
  await from.press("Send");
  await to.press("Send");
  await from.type(text);
  await from.press(`Send to PC-${to.name}`);
  await from.sees("Sent");
  await until(
    `${to.name} received`,
    async () => (await to.received())[0] === text,
  );
}
await manual(b, a, THAI);
await a.press("Copy text from PC-b");
await until("a clipboard", () => a.clipboard() === THAI);
await manual(a, b, `${THAI} back`);
passed("manual");

await a.setAuto(true);
await b.setAuto(true);
const times = [];
for (const [from, to] of [
  [a, b],
  [b, a],
]) {
  for (let i = 0; i < 5; i++) {
    const text = `PV18-MARKER auto ${from.name}${i}`;
    const start = Date.now();
    from.copy(text);
    while (to.clipboard() !== text) {
      assert(Date.now() - start < 10_000, `${text} did not arrive`);
      await sleep(10);
    }
    times.push(Date.now() - start);
    await sleep(300);
  }
}
passed("auto", `slowest ${Math.max(...times)} ms`);

await a.setAuto(false);
await b.setAuto(false);
b.link("down");
await a.type("PV18-MARKER while down");
await a.press("Send to PC-b", 5000);
await a.sees("The device is offline or not on this network", 30_000);
b.link("up");
await sleep(1000);
await manual(a, b, "PV18-MARKER after reconnect");
assert(!(await b.received()).includes("PV18-MARKER while down"));
passed("disconnect");

await Promise.all([a.close(), b.close()]);
await Promise.all([a.open(), b.open()]);
await manual(b, a, "PV18-MARKER after restart");
passed("restart");

await a.press("Devices");
await a.press("Unpair PC-b");
await a.sees("No paired devices yet");
await b.type("PV18-MARKER after unpair");
await b.press("Send to PC-a");
await b.sees("The device isn't trusted. Nothing was sent");
await a.press("Send");
await sleep(500);
assert(!(await a.received()).includes("PV18-MARKER after unpair"));
passed("unpair");

const capture = readFileSync(`${work}/link.pcap`);
assert(capture.length > 20_000, `capture has ${capture.length} bytes`);
for (const secret of ["PV18-MARKER", "PC-a", codes[0], "สวัสดี"]) {
  assert(!capture.includes(secret), `${secret} is readable on the link`);
}
passed("capture", `${capture.length} bytes`);
await Promise.all([a.close(), b.close()]);
