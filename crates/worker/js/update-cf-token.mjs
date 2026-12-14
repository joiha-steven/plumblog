// The one place the Worker's JS handles the text of a Cloudflare token (decisions
// 2026-12-07-update-js, 2026-12-14-one-token): which secret a remembered one is kept in, which
// token a request means, its shape, and taking it out of any text before that text reaches an
// answer, a log line or R2. The wasm's twin is crates/worker/src/cf_token.rs. Named update-* so
// that it ships and is counted with the updater (scripts/worker-entry).

/** The Worker secret a remembered token is kept in. */
export const TOKEN_SECRET = "UPDATE_TOKEN";
// Error text kept for the log.
const DETAIL_MAX = 300;

/** The token the owner pasted into this request, else "". */
export const pasted = (fields) => (typeof fields?.token === "string" ? fields.token.trim() : "");

/** The token this Worker keeps, else "". */
export const remembered = (env) => String(env[TOKEN_SECRET] ?? "").trim();

/** A pasted token: printable ASCII without spaces, of a sane length (anything else could break the header). */
export const tokenShaped = (t) => t.length >= 20 && t.length <= 512 && /^[\x21-\x7e]+$/.test(t);

/** `text` without any of `tokens` in it, then cut to DETAIL_MAX (never cut first: that could leave half a token). */
export function scrub(text, ...tokens) {
  const clean = tokens.reduce((out, t) => (t ? out.split(t).join("[token]") : out), String(text));
  return [...clean].slice(0, DETAIL_MAX).join("");
}
