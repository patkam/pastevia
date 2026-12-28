import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createServer } from "node:http";
import { networkInterfaces } from "node:os";
import { until } from "./two-apps.mjs";

const APP = "/Applications/Pastevia.app";
const PAGE = `
on textsOf(item_)
  set texts to {}
  tell application "System Events"
    try
      set end of texts to (name of item_) as text
    end try
    try
      set end of texts to (description of item_) as text
    end try
    try
      set end of texts to (value of item_) as text
    end try
  end tell
  return texts
end textsOf

on run {task_, wanted}
  set listing to ""
  tell application "System Events" to set items_ to entire contents of window 1 of (first process whose bundle identifier is "com.pastevia.app")
  repeat with item_ in items_
    set texts to textsOf(item_) as text
    if task_ is "list" then set listing to listing & texts & linefeed
    if task_ is not "list" and texts contains wanted then
      if task_ is "look" then return "done"
      tell application "System Events"
        if task_ is "focus" and role of item_ is "AXTextField" then
          set focused of item_ to true
          return "done"
        end if
        if task_ is "press" and role of item_ is "AXButton" then
          click item_
          return "done"
        end if
      end tell
    end if
  end repeat
  return listing
end run
`;

const run = (command, args, input) =>
  execFileSync(command, args, {
    encoding: "utf8",
    timeout: 60_000,
    input,
  }).trim();
const page = (action, text) => run("osascript", ["-e", PAGE, action, text]);
const press = (text) =>
  until(`press ${text}`, () => page("press", text) === "done", 60_000);
const see = (text) =>
  until(`see ${text}`, () => page("look", text) === "done", 60_000);

const address = Object.values(networkInterfaces())
  .flat()
  .find((item) => item.family === "IPv4" && !item.internal)?.address;
assert(address);

const steps = {
  address: () => `${address}:47321`,
  open: async () => {
    run("open", [APP]);
    await see("Devices");
  },
  wait: async () => {
    await press("Devices");
    await press("Wait for device");
    await see("Waiting for the other device");
  },
  match: async (code) => {
    assert.match(code, /^\d{6}$/);
    await see(code.slice(0, 3));
    await see(code.slice(3));
    await press("Codes match");
  },
  paired: () => see("Paired with"),
  received: async (text) => {
    await press("Send");
    await see(text);
  },
  quit: async () => {
    run("osascript", ["-e", 'quit app id "com.pastevia.app"']);
    await until("the Mac app quits", () => {
      try {
        run("pgrep", ["-f", `${APP}/Contents/MacOS/`]);
        return false;
      } catch {
        return true;
      }
    });
  },
  send: async (text) => {
    run("open", [APP]);
    await press("Devices");
    await until("focus address", () => page("focus", "IP:port") === "done");
    run("osascript", [
      "-e",
      `tell application "System Events" to keystroke "${address}:47321"`,
    ]);
    await press("Add");
    run("pbcopy", [], text);
    await press("Send");
    await see("1 of 1 devices online");
    await press("Paste from clipboard");
    await press("Send to");
    await see("Sent");
  },
};

createServer(async (request, response) => {
  const url = new URL(request.url, "http://127.0.0.1");
  const name = url.pathname.slice(1);
  try {
    const answer = await steps[name](url.searchParams.get("text") ?? "");
    console.log(`ok mac ${name}`);
    response.end(typeof answer === "string" ? answer : "ok");
  } catch (error) {
    console.error(`mac ${name}`, error);
    try {
      console.error(page("list", ""));
    } catch {}
    response.statusCode = 500;
    response.end(String(error));
  }
}).listen(8098, "127.0.0.1");
