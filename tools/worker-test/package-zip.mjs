// Package zips for the Worker tests, built as crates/cli/src/package/pack.rs `zip` builds them:
// stored members, package.json then the files then (when signed) minisign.pub and
// SHA256SUMS.minisig, SHA256SUMS last; signed by a minisign Ed25519 key made here.
import { createHash, generateKeyPairSync, randomBytes, sign } from "node:crypto";

const sha = (b) => createHash("sha256").update(b).digest("hex");

const TABLE = Array.from({ length: 256 }, (_, n) => {
  let c = n;
  for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  return c >>> 0;
});
function crc32(b) {
  let c = 0xffffffff;
  for (const x of b) c = TABLE[(c ^ x) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}

/** crates/cli/src/package/zip.rs `write`: `members` ([name, bytes]) in order. */
export function zipOf(members) {
  const u16 = (n) => Buffer.from([n & 0xff, (n >>> 8) & 0xff]);
  const u32 = (n) => {
    const b = Buffer.alloc(4);
    b.writeUInt32LE(n >>> 0);
    return b;
  };
  const out = [];
  const dir = [];
  let at = 0;
  for (const [name, raw] of members) {
    const [n, data] = [Buffer.from(name), Buffer.from(raw)];
    // Version 2.0, no flags, stored, time 0, date 1980-01-01.
    const common = Buffer.concat([Buffer.from([20, 0, 0, 0, 0, 0, 0, 0]), u16(0x21), u32(crc32(data)), u32(data.length), u32(data.length), u16(n.length)]);
    const local = Buffer.concat([u32(0x04034b50), common, u16(0), n, data]);
    dir.push(Buffer.concat([u32(0x02014b50), u16(20), common, Buffer.alloc(12), u32(at), n]));
    out.push(local);
    at += local.length;
  }
  const d = Buffer.concat(dir);
  const end = Buffer.concat([u32(0x06054b50), Buffer.alloc(4), u16(members.length), u16(members.length), u32(d.length), u32(at), u16(0)]);
  return Buffer.concat([...out, d, end]);
}

/** A minisign key: `sign(data, trusted)` makes a `.minisig`; `pub` is the `minisign.pub` text. */
export function minisignKey() {
  const { privateKey, publicKey } = generateKeyPairSync("ed25519");
  const id = randomBytes(8);
  const raw = Buffer.from(publicKey.export({ format: "jwk" }).x, "base64url");
  const pub = `untrusted comment: minisign public key\n${Buffer.concat([Buffer.from("Ed"), id, raw]).toString("base64")}\n`;
  return {
    pub,
    key: raw.toString("hex"),
    sign(data, trusted) {
      const sig = sign(null, Buffer.from(data), privateKey);
      const global = sign(null, Buffer.concat([sig, Buffer.from(trusted)]), privateKey);
      const line = Buffer.concat([Buffer.from("Ed"), id, sig]).toString("base64");
      return `untrusted comment: signature\n${line}\ntrusted comment: ${trusted}\n${global.toString("base64")}\n`;
    },
  };
}

/**
 * The zip of theme document `doc` (bytes, with `id` and `version`) and its `files` ([bytes]),
 * signed by `key` (`minisignKey()`) unless null. `tamper(members)` may change the members after
 * signing.
 */
export function packageZip(doc, files, key, tamper = (m) => m) {
  const { id, version } = JSON.parse(doc);
  const members = [["package.json", doc], ...files.map((f) => [sha(f), f])];
  const sums = members.map(([n, b]) => `${sha(b)}  ${n}\n`).join("");
  if (key) members.push(["minisign.pub", key.pub], ["SHA256SUMS.minisig", key.sign(sums, `package:${id}\tversion:${version}`)]);
  members.push(["SHA256SUMS", sums]);
  return zipOf(tamper(members));
}
