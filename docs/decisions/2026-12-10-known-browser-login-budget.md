# A known browser has its own sign-in budget per login

**Problem.** Failed password sign-ins count on a key per login. Past the lock (5 failures
without Turnstile, 20 with it) the login is refused for 15 minutes, for everyone. Anyone who
knows the owner's login name could repeat that every window and keep the owner out of their
own blog. The known-browser cookie only spared the site-wide cap, not this lock.

**Decision.** The known-browser cookie now names the account it was issued to (the user id is
under its HMAC). A request whose cookie was issued to the account being signed into counts its
password attempts on a key made of the login and that cookie, not on the shared login key.
A cookie from another account, an older cookie that names none, or a made-up one gets no
separate budget, so signing in elsewhere never buys extra guesses at someone else's login. The
cookie cannot be forged (HMAC under a per-site key); a stolen one gets only its own 5 tries
per window; the per-address limit still applies. Older cookies still skip the site-wide cap. Passkey sign-in already
had its own key per credential, so it was never affected.

**Not done.** A browser that never signed in here (new phone, cleared cookies) can still be
locked out by a stranger until the window ends; the way in is a passkey, Turnstile, or a
sign-in from a browser that signed in before. Test: `tools/worker-test/auth.test.mjs`.
