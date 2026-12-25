import { createHash, createPublicKey, verify } from "node:crypto";
import { readFileSync } from "node:fs";
import { basename } from "node:path";

const [notesFile, base, ...given] = process.argv.slice(2);
const read = (file) =>
  JSON.parse(readFileSync(new URL(`../../${file}`, import.meta.url), "utf8"));
const conf = read("src-core/tauri.conf.json");
const pubkey = process.env.UPDATE_PUBKEY ?? conf.plugins.updater.pubkey;
const version = conf.version;

const linesOf = (text) =>
  Buffer.from(text, "base64").toString("utf8").trim().split("\n");
const bytesOf = (line) => Buffer.from(line, "base64");

const trusted = bytesOf(linesOf(pubkey)[1]);
const keyId = trusted.subarray(2, 10);
const key = createPublicKey({
  key: {
    kty: "OKP",
    crv: "Ed25519",
    x: trusted.subarray(10).toString("base64url"),
  },
  format: "jwk",
});

function signatureOf(file) {
  const text = readFileSync(`${file}.sig`, "utf8").trim();
  const signed = bytesOf(linesOf(text)[1]);
  const digest = createHash("blake2b512").update(readFileSync(file)).digest();
  if (
    !signed.subarray(2, 10).equals(keyId) ||
    !verify(null, digest, key, signed.subarray(10))
  ) {
    throw new Error(`installed apps would refuse ${file}`);
  }
  return text;
}

const platforms = Object.fromEntries(
  given.map((item) => {
    const [system, file] = item.split("=");
    return [
      system,
      { url: `${base}/${basename(file)}`, signature: signatureOf(file) },
    ];
  }),
);
const notes = readFileSync(notesFile, "utf8");
const pub_date = new Date().toISOString();
console.log(JSON.stringify({ version, notes, pub_date, platforms }, null, 2));
