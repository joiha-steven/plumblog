# Comments waiting for you

Hear about comments that wait for your review: an outgoing webhook sends one short summary.

Comments from a new browser wait for approval. The admin already shows how many wait, in the menu and on the home screen icon. To be told elsewhere, add a webhook that listens for
`comment.pending`: Settings > Webhooks, or `POST /api/v1/webhooks` with an owner token (every field:
`blog guide api`).

```sh
blog guide api
```

What it sends, as `POST` JSON signed like every webhook (Standard Webhooks headers):

- `type`: `comment.pending`. `data.count`: comments this summary covers, at most 100 (a larger burst
  is split over several runs); `data.items`: up to 5 of them (`comment_id`, `author`, `excerpt`,
  `post.title`, `post.url`); `data.more`: the covered ones not listed; `data.waiting`: every comment
  waiting, the only count that is the true total; `data.review_url`: the admin's comment queue.
- `excerpt` is plain text, at most 140 characters, with markup and invisible characters removed. Nothing
  else of a comment is sent: no full text, email, address or browser key. It goes to whatever URL you
  set, so use an address you control.

How often: the blog checks every 10 minutes, so a summary arrives up to 10 minutes after the comment
and a burst of 30 comments is one message. A comment is announced once; approving, rejecting or
editing it sends nothing. A webhook starts from now: comments that already wait when you add it or switch it on are not sent.
A receiver that is down gets the usual retries (+10 min, +1 h, +6 h), then the delivery is marked
failed in Settings > Webhooks.

Comments that go live: a webhook can also listen for `comment.approved` (any comment becoming visible,
whether you approved it or a trusted browser posted it) and `comment.replied` (the same, for a
reply: it also names the comment it answers). Each is one signed `POST` per comment, queued by the
same 10-minute check: `data.comment` has `id`, `author`, `excerpt`, `url` (its place on the page),
`approved_at` and, for a reply, `reply_to` (`comment_id`, `author`); `data.post` has `title` and `url`.
Nothing is sent for comments that were already live when you added the webhook.

Telegram, Discord and Slack do not accept a signed JSON body as it is: they need a small relay in
between (a service that turns this body into their own message format). The blog does not ship one.
The way to be told with no setup at all is email, which comes with the mail feature (not built yet).
