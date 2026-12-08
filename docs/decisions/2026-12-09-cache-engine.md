# Cache engine: version-keyed, no purge, rules in a pure crate

Date: 2026-12-09. Section: docs/ARCHITECTURE.md, Cache engine.

**Decision.** Every cached answer is named by the deployed version, the content version and the theme tag; a change moves the version, so old entries are unreachable and nothing is ever purged. There is no clear-cache button and none is planned. The rules (keys, `Cache-Control` and `ETag` per kind, who may be stored, tag matching) live in the no-I/O crate `crates/cache`; the Worker keeps the Cache API, R2 and D1 adapters.

**Why.** A purge can fail or race; a key that names its inputs cannot serve the wrong page. A pure crate lets the rules be tested natively with golden strings and read by an AI without the Worker around them.

**Measured on the demo (2026-12-09).** Pages, feeds, sitemap and search were edge hits (0.16-0.21 s TTFB from Singapore). Defects: browsers never got a 304 on feeds and the sitemap (Cloudflare sends the tag back weak, the Worker compared it strong); HTML pages carried no `ETag` at all (Cloudflare drops a strong one from HTML it rewrites); images were never edge-cached (every view ran wasm and read R2, ~0.3 s); theme fonts were revalidated on every page view.

**Consequences.** Weak `ETag` for pages, weak match everywhere. Public media is edge-cached under the version key, so each publish makes the first view of each image per data centre read R2 once (images are small; the guarantee that unpublishing takes effect at once is kept). Bundled theme and plugin assets are linked with a hash stamp and cached for a year. Rejected: skipping the version read on hits (it is the freshness signal), `stale-while-revalidate` (it serves old content after a change), a clear-cache button (it admits the keys can be wrong).
