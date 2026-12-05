# Connect

Connect an AI client to a running blog over MCP, with the site address and an API token.

The site serves MCP at `<origin>/mcp` (Streamable HTTP, JSON answers, no session). Nothing to
install or clone: the client needs the address and a token. How the owner creates a token,
and what its scope allows, is in `blog guide write`.

```sh
blog guide write
```

## Add the server

Any MCP client that speaks Streamable HTTP and can send a header works. Claude Code:

```sh
claude mcp add --transport http plumblog https://example.com/mcp \
  --header "Authorization: Bearer $PLUMBLOG_TOKEN"
```

Other clients: server URL `https://example.com/mcp`, header
`Authorization: Bearer <token>`. Keep the token in the client's secret settings or an
environment variable, never in a file in git. A session cookie is not accepted: only a token.

## What the client gets

- Tools: one per `/api/v1` route (`post_list`, `post_get`, `post_create`, `post_update`,
  `tag_create`, `setting_put`, ...), with the same fields, checks and error codes as the API
  (`blog guide api`). The list shows only what the token may do: a `read` token sees no
  writes. Not tools: media upload, sizes and originals (raw bytes: use HTTP as in
  `blog guide write`), and user roles, disabling, deleting and invites (signed-in admin only,
  never a token).
- Resources: every guide, as `plumblog://guides/<topic>`. Read `getting-started` first. Where
  a guide says `blog guide <topic>`, read `plumblog://guides/<topic>` instead; `blog guide api`
  is not a resource, as `tools/list` already gives every field.

A tool that fails returns `isError` with `{"error": "<code>", "field": "<name>"}`: fix the named
field and call again; on `store.conflict` read the post again before you write. A request the
server refuses outright (no token, wrong token, body too large) is a JSON-RPC error with the
same `error` code in its `data`.
Limits, on every plan, per user (all its tokens share them; a new token does not help; the
owner's browser session counts its minute apart, so an agent at the limit never blocks it):
`api.rate_limited` (429, `Retry-After: 60`) after 300 writes a minute: wait a minute.
`api.daily_write_limit` (429) when the user's writes today reached `write_daily_rows` rows (default 25 000; a post save is ~40): the error has
`resets_at` (ms, next 00:00 UTC) and `Retry-After`; stop and continue after it, never retry
sooner. `media.daily_quota` (429) when today's uploads would pass `upload_daily_bytes`: the
error has `limit_bytes`, `left_bytes` and `resets_at` (ms, next 00:00 UTC); the site owner can
raise it with the setting `upload_daily_bytes`, from a signed-in session only, never with an
API token (`blog guide site`). `GET /api/v1/media/usage` (tool `media_usage`, needs `media.upload`)
answers `used_bytes`, `limit_bytes`, `left_bytes` and `resets_at` for today, so an uploader can
check the room before sending.

## Check it

Ask the client to list its plumblog tools, then to call `me`: it answers with the token's
user and effective scope. `auth.unauthenticated` means the token is wrong, expired or revoked
(changing the user's password revokes all of their tokens).
