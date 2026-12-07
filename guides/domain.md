# Domain

Serve the blog on the owner's domain, send www or the bare domain to it, and prove ownership to search engines.

A new site answers at `https://<worker>.<subdomain>.workers.dev`. `blog setup --domain <host>`
attaches a custom domain to the Worker and makes it the site's address (`origin`), which links,
feeds, the sitemap and passkeys use. Run it in the site's folder, then deploy:

```sh
blog setup --domain blog.example.com
blog deploy
```

## Before you run it

1. The domain must be a zone on Cloudflare, in the same account as the blog. If it is not, the
   owner adds it (dashboard: Add a domain, Free plan) and changes the nameservers at the registrar
   to the two Cloudflare gives. That is the owner's step, not yours; wait until the zone shows
   Active. Without it setup stops with `setup.zone_not_found` and changes nothing for the domain.
2. The Cloudflare token must include that zone (`blog guide token`).
3. If the host still has a DNS record from the old blog, Cloudflare may refuse to attach over it.
   Ask the owner, delete that one record, run setup again. Mail (MX) and TXT records stay.
4. Tell the owner: passkeys made on the old address stop working (sign in with the password and
   add them again). The workers.dev address keeps answering unless anonymity mode is on.

`blog deploy` then checks the domain too. A new domain can take a few minutes to get its
certificate: the deploy warns and stands, because the workers.dev address passed.

## www and the bare domain

`blog` attaches one host. Pick the one readers should see (say `example.com`) and send the other
to it with a Cloudflare Redirect Rule. Ask the owner first; they can click through it themselves:

1. DNS > Records: if `www` has no record, add `AAAA`, name `www`, address `100::`, Proxied.
2. Rules > Redirect Rules > Create rule. If incoming requests match: Hostname equals
   `www.example.com`. Then: Dynamic, expression `concat("https://example.com", http.request.uri.path)`,
   status 301, Preserve query string on. Deploy.
3. Check: `curl -sI https://www.example.com/a-post` answers 301 to `https://example.com/a-post`.

Opposite direction: swap the hosts. Never serve both without a redirect: it splits search ranking.

## Change the address later

- From workers.dev to a domain: `--domain`, as above. To another custom domain: refused
  (`setup.state_mismatch`: `site.local.toml` keeps the first one), so move the site (`blog guide move`).
- `setup.origin_change_unconfirmed`: the database already stores another address than this run
  would use (a lost `site.local.toml`, another folder, a backup from another site). Keep the old
  one with `--domain <its host>`; to really move, add `--change-origin`.

## Search Console and other ownership checks

- Domain property (covers every host): Search Console gives a TXT value
  `google-site-verification=...`. In Cloudflare, DNS > Records > Add: type TXT, name `@`, content
  that value. Then press Verify. Keep the record: Google checks it again later.
- URL-prefix property, HTML tag method: read the current `head` with
  `GET /api/v1/plugins/custom-html/options`, add the tag to it, and write it back with
  `PUT /api/v1/plugins/custom-html/options/head`
  `{"value": "<old head><meta name=\"google-site-verification\" content=\"...\">"}` (the value
  replaces the whole option). Then `PUT /api/v1/plugins/custom-html` `{"enabled": true}`.
- Then submit `<origin>/sitemap.xml`. Bing Webmaster Tools can import the Search Console site.
