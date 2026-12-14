# No request waits for another request's work

Status: Accepted

A request never awaits something another request's I/O will finish (a shared in-flight fetch, a
queue of wakers). Cloudflare cancels the waiter as hung and answers 500 (error 1101), and writes
no system log line, since the code never gets to run.

The reader-languages asset did this: requests arriving while the first one fetched it waited for
its answer. 300 parallel searches right after a deploy gave 98 errors (issue #900). Each request
now fetches its own copy until the isolate has one. The cost is a few extra asset reads in the
first moments of an isolate; the asset is parsed once.

Keeping the single fetch and having waiters poll on a timer was rejected: a request cancelled
mid-fetch never finishes and never says so, so the waiters would need their own give-up rule to
save one asset read.

What is kept in the isolate for later requests is finished values (`OnceLock`, `thread_local`
caches), never a future or a waker.
