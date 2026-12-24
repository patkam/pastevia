import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { readFileSync } from "node:fs";
import { checkCapture, Device, pairAndSync } from "./two-apps.mjs";

const [app, work] = process.argv.slice(2);

class LinuxDevice extends Device {
  constructor(name, ip) {
    super(name, ip, app);
    this.display = readFileSync(`${work}/${name}/display`, "utf8").trim();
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

const a = new LinuxDevice("a", "10.47.0.1");
const b = new LinuxDevice("b", "10.47.0.2");
assert.notEqual(a.display, b.display);
const code = await pairAndSync(a, b);
checkCapture(readFileSync(`${work}/link.pcap`), code);
await Promise.all([a.close(), b.close()]);
