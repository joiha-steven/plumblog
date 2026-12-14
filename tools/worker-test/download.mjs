// A download a test depends on. A dropped connection or a server error is tried again until
// `totalMs` is used up (#886); any other answer is final. The caller checks the bytes.
const TOTAL_MS = 300_000;
// One try, headers and body: a stalled connection is given up and opened anew.
const ATTEMPT_MS = 60_000;

/** The body of `url` as a Buffer, or an error that says what was waited for and why it failed. */
export async function download(url, { totalMs = TOTAL_MS, attemptMs = ATTEMPT_MS } = {}) {
  const started = Date.now();
  for (let attempt = 1; ; attempt++) {
    let failure;
    try {
      const res = await fetch(url, { signal: AbortSignal.timeout(attemptMs) });
      if (res.status === 200) return Buffer.from(await res.arrayBuffer());
      // The status is the answer: a connection that drops while the unread body is thrown
      // away must not turn a 404 into a network error.
      await res.body?.cancel().catch(() => {});
      failure = { why: `HTTP ${res.status}`, final: res.status < 500 && res.status !== 429 };
    } catch (e) {
      failure = { why: e.cause ? `${e.message} (${e.cause.message})` : e.message, final: false };
    }
    if (failure.final) throw new Error(`could not download: ${failure.why} from ${url}`);
    const wait = Math.min(1000 * 2 ** (attempt - 1), 15_000);
    const spent = Date.now() - started;
    const note = `attempt ${attempt} for ${url} failed after ${(spent / 1000).toFixed(1)} s: ${failure.why}`;
    if (spent + wait >= totalMs) throw new Error(`gave up downloading (limit ${totalMs / 1000} s); ${note}`);
    console.error(`worker-test: waiting for a download; ${note}; next try in ${wait / 1000} s`);
    await new Promise((ok) => setTimeout(ok, wait));
  }
}
