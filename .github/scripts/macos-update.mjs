import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync, rmSync } from "node:fs";
import { until } from "./two-apps.mjs";
import { serveUpdate } from "./update-server.mjs";

const [folder] = process.argv.slice(2);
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

on run {action, wanted}
  set listing to ""
  tell application "System Events" to set items_ to entire contents of window 1 of (first process whose bundle identifier is "com.pastevia.app")
  repeat with item_ in items_
    set texts to textsOf(item_) as text
    if action is "list" then set listing to listing & texts & linefeed
    if action is not "list" and texts contains wanted then
      if action is "look" then return "done"
      tell application "System Events"
        if role of item_ is "AXButton" then
          click item_
          return "done"
        end if
      end tell
    end if
  end repeat
  return listing
end run
`;

const run = (command, ...args) =>
  execFileSync(command, args, { encoding: "utf8", timeout: 60_000 }).trim();

function attempt(command, ...args) {
  try {
    return run(command, ...args);
  } catch {
    return "";
  }
}

const page = (action, text) => run("osascript", "-e", PAGE, action, text);
const press = (text) =>
  until(`press ${text}`, () => page("press", text) === "done", 90_000);
const see = (text) =>
  until(`see ${text}`, () => page("look", text) === "done", 90_000);
const version = () =>
  run(
    "plutil",
    "-extract",
    "CFBundleShortVersionString",
    "raw",
    `${APP}/Contents/Info.plist`,
  );
const running = () => attempt("pgrep", "-f", `${APP}/Contents/MacOS/`);
const forgetIdentity = () =>
  attempt("security", "delete-generic-password", "-s", "pastevia");
const place = (archive) => {
  rmSync(APP, { recursive: true, force: true });
  run("tar", "-xzf", `${folder}/${archive}`, "-C", "/Applications");
  assert(existsSync(APP));
};

place("new.app.tar.gz");
const wanted = version();
place("old.app.tar.gz");
assert.equal(version(), "0.1.0");
forgetIdentity();
const serveGenuine = await serveUpdate(
  `${folder}/latest.json`,
  `${folder}/new.app.tar.gz`,
);

try {
  run("open", APP);
  await press(`Update to ${wanted}`);
  await press("Update and reopen");
  await see("The update did not work");
  assert.equal(version(), "0.1.0");
  console.log("ok an altered update is refused");

  const old = running();
  forgetIdentity();
  await serveGenuine();
  await press("Update and reopen");
  await until(
    "the new version is in place",
    () => version() === wanted,
    90_000,
  );
  await until(
    "the app opens again",
    () => running() !== "" && running() !== old,
    60_000,
  );
  await see("Settings");
  run("codesign", "--verify", "--deep", "--strict", APP);
  console.log(`ok the app updated itself to ${wanted} and opened again`);
} catch (error) {
  console.error(attempt("osascript", "-e", PAGE, "list", ""));
  throw error;
} finally {
  attempt("pkill", "-f", `${APP}/Contents/MacOS/`);
}

place("old.app.tar.gz");
run("open", APP);
const asks = await until(
  "the keychain question",
  () => attempt("pgrep", "-x", "SecurityAgent") !== "",
  20_000,
).catch(() => false);
console.log(`another build asks before it reads the identity: ${asks}`);
process.exit(0);
