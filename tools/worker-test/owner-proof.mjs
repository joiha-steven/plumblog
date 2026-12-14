// The owner's re-authentication for the update token routes (#908): storing, forgetting or
// viewing the stored Cloudflare token needs the current password, as adding a passkey does.
// `PASSWORD` is the stretched form the browser sends; `PASSWORD_HASH` the server's hash of it.

import { pbkdf2Sync, randomBytes } from "node:crypto";

export const PASSWORD = randomBytes(32).toString("base64url");

function serverHash(pw) {
  const salt = randomBytes(16);
  const h = pbkdf2Sync(Buffer.from(pw, "base64url"), salt, 1000, 32, "sha256");
  return `p1$1000$${salt.toString("base64url")}$${h.toString("base64url")}`;
}

/** SQL text for the `password_hash` column (quoted). */
export const PASSWORD_HASH = `'${serverHash(PASSWORD)}'`;

/** `body` with the proof added when `path` is a token route and the body carries none. */
export function withProof(path, body) {
  if (!/\/update\/token(\/view)?$/.test(path) || !body || typeof body !== "object") return body;
  return "current_password" in body || "reauth_credential_id" in body ? body : { ...body, current_password: PASSWORD };
}
