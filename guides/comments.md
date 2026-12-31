# Comments waiting for you

Hear about comments that wait for your review: an outgoing webhook sends one short summary.

Comments refused? Settings > Comments says if the bot check (Turnstile) is off; the owner turns it on there, with a stored Cloudflare token.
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
## Email (off by default)

One plain-text email when comments wait for you, through Cloudflare Email. Only the owner can set it
(a signed-in session; API tokens are refused, so a leaked token cannot redirect the mail).

1. In Cloudflare, onboard a sending domain for Cloudflare Email and verify your own address.
2. Add an Email binding named `EMAIL` to this Worker (Workers > this Worker > Settings > Bindings).
   Known gap: `blog deploy` does not carry it over yet, so re-add it after a deploy.
3. Settings > Comments > Email: set `Send to`, `Sent from` (an address on the domain), switch it on.

- Starts from now: comments already waiting are not mailed. At most one mail an hour: up to 5
  comments by name (a 140-character excerpt, the post's title and link), the rest counted. Never a
  commenter's address or browser key. A refused send retries after 10 minutes, doubling up to 6 hours.
- Anonymity mode keeps email off: switching it on turns the digest off and forgets both addresses.

**Readers' reply emails** need the Workers Paid plan, steps 1 and 2, and a `Sent from` address; then
switch on "Let readers subscribe to replies". The form offers a box and an address field. The reader
gets one mail naming the site and post (never the comment) and must open its link and press the
button. Unconfirmed requests go after 7 days. Once confirmed, an approved reply to that comment mails the replier's name, an excerpt, a link and a one-click
unsubscribe (never to the replier; none while off; at most 100 a day, one an hour per reader).
Unsubscribing deletes the address, so does switching off (unconfirmed) or anonymity mode (all).
Addresses live only in the database: `blog backup` keeps them, no page, export, log or webhook shows them.
