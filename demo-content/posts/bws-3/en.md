---
slug: fast-pages-on-a-free-plan
title: Fast pages on a free plan
excerpt: Tomasz measures the workshop site on cold and warm cache, does the arithmetic on the average, and finds out which three numbers he can actually control.
tags: [software, performance]
series: building-the-workshop-site
series_position: 3
status: published
published_at: 2025-08-21T08:00:00Z
pinned: false
kind: post
comments: true
---
## Why I measured at all

The site is hosted on a free plan. I say that so nobody thinks we have a secret machine somewhere. There is a cap on how many requests we can make to the origin each day, and a much more generous allowance for files served from the provider's cache. Everything I did in this stage follows from that one asymmetry: make the cache do the work.

I measured before touching anything, because I have been wrong about what is slow too many times. All numbers below are ours, taken from a laptop on home fibre and a phone on a mobile connection, over two weeks in July. They are not a benchmark of anything but this site.

![A bar chart of page response time in milliseconds on cold and warm cache](media:latency-chart "Response time for the home page, cold against warm cache. Ours, measured from home fibre in July.")

### The cold request

A cold request is the first one for a page after the cache has forgotten it. It travels all the way to our origin, which reads a file, and comes back. Because the pages are pre-built, there is no database and no rendering at that point. The slowest part is distance and not work.

### The warm request

A warm request is answered by a cache node near the visitor. No origin, no file read. This is where the large difference comes from, and there is nothing clever in it. The machine that answers is closer.

## The measurements

I fetched each of four pages fifty times cold and fifty times warm and took the median. Cold means I added a random query string, so the cache had never seen the address.

| Page | Cold (ms) | Warm (ms) | Size (KB) |
|:---|---:|---:|---:|
| Home | 410 | 38 | 96 |
| A post with no photographs | 385 | 34 | 41 |
| A post with six photographs | 430 | 41 | 780 |
| Tag index | 395 | 36 | 52 |

Two things stand out. The cold times barely differ between pages, even though one page is nineteen times heavier than another, which tells me transfer size is not what hurts on a cold request. And the warm times are about a tenth of the cold ones, on every page.

> [!IMPORTANT]
> These are medians of one site on one plan, from two places. The shape of the result should travel to other small sites. The exact milliseconds will not, so please measure your own before copying anything we did.

## What a visitor actually experiences

A visitor does not get either number. They get a mix, and the mix depends on how often the cache holds the page they ask for. The average response time is the warm time weighted by the hit ratio, plus the cold time weighted by what is left over:

$$
\bar{t} = h \cdot t_{\text{warm}} + (1 - h) \cdot t_{\text{cold}}
$$

where $h$ is the cache hit ratio, the share of requests answered from cache. Over the two weeks the provider's dashboard reported $h = 0.92$ for the site as a whole. Taking the home page numbers from the table:

$$
\bar{t} = 0.92 \cdot 38 + 0.08 \cdot 410 = 34.96 + 32.8 \approx 68 \text{ ms}
$$

The second term is the interesting one. Only 8 percent of requests are cold, and yet they account for nearly half of the average, 32.8 of 68 milliseconds. So raising $h$ from 0.92 to 0.97 would give $0.97 \cdot 38 + 0.03 \cdot 410 = 36.86 + 12.3 \approx 49$ ms. Five points of hit ratio buy nineteen milliseconds. Making the warm path 4 ms faster would buy under 4 ms. I stopped looking at the warm path.

## What I could control

### Cache lifetime

Pages only change when we publish, so I set a long lifetime on the pages and on everything they load. Photographs and the stylesheet get a year, and their file names include a short hash of the contents, so a changed file gets a new name and the old one is simply never asked for again. The pages themselves get a shorter lifetime, a few hours, and a rebuild purges them.

### The first byte

The home page is 96 KB, and about 60 KB of that is a photograph that I moved lower down and marked to load lazily. The first screen is now text and the stylesheet, about 14 KB over the wire after compression. On the phone with one bar of signal, that is the difference you can feel.

### Not breaking the cache

The mistake that cost me most was a small one. For a week the pages had a `Set-Cookie` header on them from a visitor counter I had added and forgotten. Many caches refuse to store a response with a cookie, so my hit ratio sat at 0.61 for that week. I found it by reading the response headers of a page I believed was cached, and the counter was gone within the hour. I do not miss the counter. I did not have a single visitor I could not otherwise guess at.

## Where it stands

The home page on a warm cache answers in 38 ms, on a cold cache in 410 ms, and the average over a fortnight was 68 ms. On a mobile connection the first content shows in about 0.6 seconds.

I am sure there are sites at 20 ms and I am not trying to beat them. We have forty-one pages and a handful of readers a day, and Ines would like to know when the next one is coming. Search is next, and it has to work without a server, which I have strong feelings about.
