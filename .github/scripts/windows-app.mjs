import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { setTimeout as sleep } from "node:timers/promises";
import {
  checkCapture,
  Device,
  manual,
  pairAndSync,
  passed,
  until,
} from "./two-apps.mjs";
import { serveUpdate } from "./update-server.mjs";

const [mode, app, ...rest] = process.argv.slice(2);
const [distro, scripts] = rest;
const OFFLINE = "The device is offline or not on this network";

function powershell(script, input) {
  return execFileSync(
    "powershell",
    [
      "-NoProfile",
      "-NonInteractive",
      "-Command",
      `$ErrorActionPreference = 'Stop'; [Console]::InputEncoding = [Console]::OutputEncoding = New-Object Text.UTF8Encoding $false; ${script}`,
    ],
    { encoding: "utf8", input },
  );
}

const linux = (...args) => ["wsl", ["-d", distro, "-u", "root", "--", ...args]];

class WindowsDevice extends Device {
  async open() {
    spawn(app, [], {
      detached: true,
      stdio: "ignore",
    }).unref();
    await this.connect();
  }

  async connect() {
    const page = await until(`${this.name} page target`, async () => {
      const res = await fetch("http://127.0.0.1:9222/json");
      return (await res.json()).find((t) => t.type === "page");
    });
    this.socket = new WebSocket(page.webSocketDebuggerUrl);
    this.waiting = new Map();
    this.next = 0;
    this.socket.onmessage = ({ data }) => {
      const { id, result, error } = JSON.parse(data);
      this.waiting.get(id)?.(error ?? result);
      this.waiting.delete(id);
    };
    await new Promise((ok, fail) => {
      this.socket.onopen = ok;
      this.socket.onerror = () => fail(new Error("no debugger"));
    });
    await until(`${this.name} page`, () =>
      this.run("return !!document.querySelector('h1')"),
    );
  }

  async close() {
    this.socket.close();
    execFileSync("taskkill", ["/F", "/T", "/IM", "pastevia.exe"]);
    await sleep(1500);
  }

  async run(script, ...args) {
    const id = ++this.next;
    const answer = new Promise((ok) => this.waiting.set(id, ok));
    this.socket.send(
      JSON.stringify({
        id,
        method: "Runtime.evaluate",
        params: {
          expression: `(function () { ${script} }).apply(null, ${JSON.stringify(args)})`,
          returnByValue: true,
          userGesture: true,
        },
      }),
    );
    const got = await answer;
    if (!got.result || got.exceptionDetails) {
      throw new Error(`${this.name}: ${JSON.stringify(got)}`);
    }
    return got.result.value;
  }

  press(label, ms) {
    return until(
      `${this.name} can press ${label}`,
      () =>
        this.run(
          `const label = arguments[0];
           const button = [...document.querySelectorAll("button")].find((b) =>
             !b.disabled && (b.getAttribute("aria-label") ?? b.textContent.trim().replace(/\\s+/g, " ")) === label);
           button?.click();
           return !!button;`,
          label,
        ),
      ms,
    );
  }

  clipboard() {
    return Buffer.from(
      powershell(
        "[Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes([string](Get-Clipboard -Raw)))",
      ),
      "base64",
    ).toString("utf8");
  }

  copy(text) {
    powershell("Set-Clipboard -Value ([Console]::In.ReadToEnd())", text);
  }

  network(category) {
    powershell(
      `Set-NetConnectionProfile -InterfaceAlias 'vEthernet (pvlan)' -NetworkCategory ${category}`,
    );
  }

  async moveTo(ip) {
    powershell(
      `Remove-NetIPAddress -InterfaceAlias 'vEthernet (pvlan)' -IPAddress ${this.ip} -Confirm:$false; New-NetIPAddress -InterfaceAlias 'vEthernet (pvlan)' -IPAddress ${ip} -PrefixLength 24 | Out-Null`,
    );
    this.ip = ip;
    await until(
      `${this.name} network is private`,
      () => {
        this.network("Private");
        return true;
      },
      60_000,
    );
  }
}

class WslDevice extends Device {
  clip(...args) {
    return linux(
      "env",
      "DISPLAY=:42",
      "xclip",
      "-selection",
      "clipboard",
      ...args,
    );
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
    const [cmd, args] = this.clip("-quiet", "-i");
    spawn(cmd, args, { stdio: ["pipe", "ignore", "ignore"] }).stdin.end(text);
  }

  link(state) {
    execFileSync(...linux("ip", "link", "set", "eth0", state));
  }
}

async function windowsOnly(a, b) {
  a.network("Public");
  await sleep(2000);
  await b.type("PV18-MARKER to a public network");
  await b.press("Send to PC-a");
  await b.sees(OFFLINE, 30_000);
  passed("public refuses");
  a.network("Private");
  await sleep(2000);
  await manual(b, a, "PV18-MARKER to a private network");
  assert(
    !(await a.received()).includes("PV18-MARKER to a public network"),
    "a text crossed the public network",
  );
  passed("private accepts");
  await manual(
    b,
    a,
    Array.from({ length: 9 }, (_, i) => `PV18-MARKER ${i}`).join("\n"),
  );
  await a.press("Show 3 more lines");
  await until(
    "the whole text is shown",
    async () => !(await a.text()).includes("Show 3 more lines"),
  );
  passed("long text");
  await a.moveTo("10.47.0.3");
  const start = Date.now();
  await b.press("Devices");
  await b.sees(a.ip, 60_000);
  await manual(b, a, "PV18-MARKER to a new address");
  await manual(a, b, "PV18-MARKER from a new address");
  passed("new address", `${Date.now() - start} ms`);
}

const a = new WindowsDevice("a", "10.47.0.1", app);

const name = () =>
  a.run('return document.querySelector("#device-name")?.value');

async function openSettings() {
  await a.open();
  await a.press("Settings");
  await until("name field", name);
}

if (mode === "first") {
  await openSettings();
  await a.fill("#device-name", "PC-kept");
  await a.press("Save name");
  await a.sees("Name saved");
  assert.equal(await name(), "PC-kept");
  process.exit(0);
}

if (mode === "upgraded") {
  await openSettings();
  assert.equal(await name(), "PC-kept");
  await a.close();
  process.exit(0);
}

if (mode === "update") {
  const [installer, announcement, version] = rest;
  const serveGenuine = await serveUpdate(announcement, installer);
  await a.open();
  await a.press(`Update to ${version}`, 60_000);
  await a.press("Update and reopen");
  await a.sees("The update did not work", 60_000);
  passed("an altered update is refused");
  await serveGenuine();
  await a.press("Update and reopen");
  await until(
    "the new version is installed",
    () =>
      powershell(
        "(Get-ItemProperty 'HKLM:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Pastevia').DisplayVersion",
      ).trim() === version,
    180_000,
  );
  await a.connect();
  await a.sees("Pastevia");
  passed("the app opens again by itself");
  await a.close();
  process.exit(0);
}

const side = spawn(
  ...linux("bash", `${scripts}/windows-app-linux-side.sh`, scripts),
  {
    stdio: "inherit",
  },
);
try {
  const b = new WslDevice("b", "10.47.0.2", "/usr/bin/pastevia");
  const code = await pairAndSync(a, b, windowsOnly);
  checkCapture(
    execFileSync(...linux("cat", "/tmp/link.pcap"), {
      maxBuffer: 64 * 1024 * 1024,
    }),
    code,
  );
  await Promise.all([a.close(), b.close()]);
} catch (e) {
  console.error(e);
  console.error(await a.text().catch((x) => x.message));
  console.error(
    execFileSync(...linux("tail", "-n", "20", "/tmp/side.log"), {
      encoding: "utf8",
    }),
  );
  process.exitCode = 1;
} finally {
  side.kill();
  process.exit();
}
