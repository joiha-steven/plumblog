// The run's first three steps (decision 2026-12-07-update-js): the signed SHA256SUMS, the pack
// index it lists, and the blob, streamed from GitHub into R2 with R2 checking its SHA-256. Each
// step is one request; a refusal of the release ends the run (Fail), a network failure only
// this request (Halt).

import { download, FetchError } from "./update-fetch.mjs";
import { file, MAX_MINISIG_BYTES, MINISIG_NAME, SUMS_NAME, Unreachable } from "./update-github.mjs";
import { parsePublicKey, verifyMinisig } from "./update-minisign.mjs";
import { gate, indexName, MAX_INDEX_BYTES, parseSums, parseVersion, SUMS_MAX_BYTES, sumsGet } from "./update-pack.mjs";
import { advance, BLOB_FILE, Fail, Halt, INDEX_FILE, loadIndex, stagedKey } from "./update-step-kit.mjs";

const utf8 = new TextDecoder();

// A release file, or a Halt when GitHub cannot be reached (the run waits for `next`).
const got = (p) =>
  p.catch((e) => {
    throw e instanceof Unreachable ? new Halt("github_unreachable", e.message) : e;
  });

// The gate's inputs every step shares: what runs now, and the release.
const versions = (c, run) => ({ running: parseVersion(c.running.version), release: parseVersion(run.version) });

/** `verify_sums`: SHA256SUMS and its .minisig, both signatures under the built-in key, then the gate up to the index. */
export async function verifySums(c, run) {
  const tag = `v${run.version}`;
  const sums = await got(file(c.bases, tag, SUMS_NAME, SUMS_MAX_BYTES));
  const minisig = await got(file(c.bases, tag, MINISIG_NAME, MAX_MINISIG_BYTES));
  if (sums === null || minisig === null) throw new Fail("pack_invalid", "no SHA256SUMS or no .minisig");
  const key = parsePublicKey(c.releaseKey);
  if (key.error) throw new Fail("signature_invalid", `release key: ${key.error}`);
  const sig = await verifyMinisig(key.ok, utf8.decode(minisig), sums);
  if (sig.error) throw new Fail("signature_invalid", `SHA256SUMS.minisig: ${sig.error}`);
  const text = utf8.decode(sums);
  const parsed = parseSums(text);
  if (parsed.error) throw new Fail("pack_invalid", `SHA256SUMS: ${parsed.error}`);
  const v = versions(c, run);
  const g = await gate({ ...v, sums: parsed.ok, trustedComment: sig.ok, index: null });
  if (g.error) throw new Fail(g.code, g.detail);
  const indexSha = sumsGet(parsed.ok, indexName(v.release));
  return advance({ ...run, sums: text, trusted_comment: sig.ok, index_sha256: indexSha }, "fetch_index");
}

/** `fetch_index`: the pack index, through the whole gate (its hash in SHA256SUMS, valid, this version, min_from), staged in R2. */
export async function fetchIndex(c, run) {
  const v = versions(c, run);
  const bytes = await got(file(c.bases, `v${run.version}`, indexName(v.release), MAX_INDEX_BYTES));
  if (bytes === null) throw new Fail("pack_invalid", "no index file");
  const sums = parseSums(run.sums ?? "");
  if (sums.error) throw new Fail("pack_invalid", "run without verified SHA256SUMS");
  const g = await gate({ ...v, sums: sums.ok, trustedComment: run.trusted_comment ?? "", index: bytes });
  if (g.error) throw new Fail(g.code, g.detail);
  if (!g.ok) throw new Fail("pack_invalid", "no index");
  await c.env.MEDIA.put(stagedKey(run, INDEX_FILE), bytes);
  return advance(run, "fetch_blob");
}

/**
 * `fetch_blob`: the blob streamed from GitHub into R2, never held in memory. The
 * FixedLengthStream refuses a body of another length and R2 refuses one whose SHA-256 is not
 * the one SHA256SUMS signed (the gate matched it to the index), so no byte is hashed here.
 */
export async function fetchBlob(c, run) {
  const index = await loadIndex(c.env.MEDIA, run);
  const { name, size, sha256 } = index.blob;
  let res;
  try {
    res = await download(c.bases, `${c.bases.githubDownload}/v${run.version}/${name}`);
  } catch (e) {
    throw e instanceof FetchError ? new Halt("github_unreachable", `${name}: ${e.message}`) : e;
  }
  if (res.status === 404) throw new Fail("pack_invalid", `no ${name}`);
  if (res.status !== 200 || !res.body) {
    await res.body?.cancel();
    throw new Halt("github_unreachable", `${name}: HTTP ${res.status}`);
  }
  const declared = res.headers.get("content-length");
  if (declared !== null && Number(declared) !== size) {
    await res.body.cancel();
    throw new Fail("hash_mismatch", `${name}: ${declared} bytes, index says ${size}`);
  }
  const { readable, writable } = new FixedLengthStream(size);
  const pump = res.body.pipeTo(writable);
  try {
    await Promise.all([c.env.MEDIA.put(stagedKey(run, BLOB_FILE), readable, { sha256 }), pump]);
  } catch (e) {
    const text = String(e?.message ?? e);
    // R2's own refusal names the checksum; a FixedLengthStream error (body cut short or too long) is the wrong file too. Only a network failure retries.
    if (/sha-?256|checksum|digest|length|bytes|FixedLength|written|ended/i.test(text)) throw new Fail("hash_mismatch", `${name}: ${text}`);
    throw new Halt("github_unreachable", `${name}: ${text}`);
  }
  return advance(run, "assets_session");
}
