// Signs a Charlie update manifest with an Ed25519 key.
// Usage:
//   node scripts/sign-update.mjs keygen <private-key.pem>   (prints the base64 public key)
//   node scripts/sign-update.mjs sign <private-key.pem> <manifest.json>   (prints the signed manifest)
import { createPrivateKey, createPublicKey, generateKeyPairSync, sign } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";

const [command, ...args] = process.argv.slice(2);

function canonical(manifest) {
  const field = (name) => typeof manifest[name] === "string" ? manifest[name].trim() : "";
  return `charlie-update-v1\n${field("version")}\n${field("notes")}\n${field("url")}\n${field("sha256").toLowerCase()}\n${field("published_at")}`;
}

if (command === "keygen") {
  const out = args[0];
  if (!out) throw new Error("usage: sign-update.mjs keygen <private-key.pem>");
  const { publicKey, privateKey } = generateKeyPairSync("ed25519");
  writeFileSync(out, privateKey.export({ type: "pkcs8", format: "pem" }));
  const raw = publicKey.export({ type: "spki", format: "der" }).subarray(-32);
  console.log(raw.toString("base64"));
} else if (command === "sign") {
  const [keyFile, manifestFile] = args;
  if (!keyFile || !manifestFile) throw new Error("usage: sign-update.mjs sign <private-key.pem> <manifest.json>");
  const key = createPrivateKey(readFileSync(keyFile));
  const manifest = JSON.parse(readFileSync(manifestFile, "utf8"));
  const signature = sign(null, Buffer.from(canonical(manifest), "utf8"), key).toString("base64");
  const signed = { version: manifest.version, notes: manifest.notes ?? "", url: manifest.url, sha256: String(manifest.sha256).toLowerCase(), published_at: manifest.published_at ?? "", signature };
  const publicRaw = createPublicKey(key).export({ type: "spki", format: "der" }).subarray(-32);
  console.error(`public key: ${publicRaw.toString("base64")}`);
  console.log(JSON.stringify(signed, null, 2));
} else {
  throw new Error("usage: sign-update.mjs keygen <private-key.pem> | sign <private-key.pem> <manifest.json>");
}
