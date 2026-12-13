// Turns core's embed markup (<div class="embed" data-provider data-id><a href=canonical>) into
// the provider's own player, as an iframe only: no provider script ever runs in this page.
// A provider left off, or no JS, keeps the plain link. Each host here is declared in
// plugin.toml under [capabilities] frames, so the page's frame-src lets only these in.
(() => {
  const cfg = document.querySelector("[data-embeds]");
  const boxes = document.querySelectorAll(".embed[data-provider][data-id]");
  if (!cfg || !boxes.length) return;
  const on = new Set(cfg.dataset.on.split(" ").filter(Boolean));
  const dark = () => {
    const t = document.documentElement.dataset.theme;
    return t ? t === "dark" : matchMedia("(prefers-color-scheme: dark)").matches;
  };
  const SB = "allow-scripts allow-same-origin allow-popups allow-popups-to-escape-sandbox";
  const PLAY = "autoplay; encrypted-media; fullscreen; picture-in-picture";
  const enc = encodeURIComponent;
  // Ids are already checked by core (crates/markdown/src/embed.rs); encoding them again
  // costs nothing and keeps any old or hand-written markup out of the URL's structure.
  const P = {
    youtube: { src: (id, go) => `https://www.youtube-nocookie.com/embed/${enc(id)}${go ? "?autoplay=1" : ""}`, allow: `accelerometer; ${PLAY}; gyroscope; clipboard-write; web-share`, sandbox: `${SB} allow-presentation` },
    vimeo: { src: (id, go) => `https://player.vimeo.com/video/${enc(id)}?dnt=1${go ? "&autoplay=1" : ""}`, allow: `${PLAY}; clipboard-write`, sandbox: `${SB} allow-presentation` },
    x: { src: (id) => `https://platform.twitter.com/embed/Tweet.html?id=${enc(id)}&dnt=true&theme=${dark() ? "dark" : "light"}`, sandbox: SB, origin: "https://platform.twitter.com", height: (d) => d?.["twttr.embed"]?.method === "twttr.private.resize" && d["twttr.embed"].params?.[0]?.height },
    instagram: { src: (id) => `https://www.instagram.com/p/${enc(id)}/embed/`, sandbox: SB, origin: "https://www.instagram.com", height: (d) => d?.type === "MEASURE" && d.details?.height },
    tiktok: { src: (id) => `https://www.tiktok.com/player/v1/${enc(id)}?rel=0`, allow: PLAY, sandbox: `${SB} allow-presentation` },
    facebook: {
      src: (id, go, href) => {
        const video = /\/(videos|watch|reel)\//.test(href);
        return `https://www.facebook.com/plugins/${video ? "video" : "post"}.php?href=${enc(href)}&show_text=${video ? "false" : "true"}`;
      },
      allow: PLAY,
      sandbox: `${SB} allow-presentation`,
    },
    spotify: {
      src: (id, go, href) => {
        const kind = /open\.spotify\.com\/(track|album|playlist|episode)\//.exec(href)?.[1];
        return kind && `https://open.spotify.com/embed/${kind}/${enc(id)}`;
      },
      allow: `${PLAY}; clipboard-write`,
      sandbox: SB,
    },
  };
  const frames = [];
  // data-t-youtube reads as dataset.tYoutube.
  const title = (box) => cfg.dataset[`t${box.dataset.provider[0].toUpperCase()}${box.dataset.provider.slice(1)}`] || "";

  const show = (box, go) => {
    const p = P[box.dataset.provider];
    const a = box.querySelector("a[href]");
    const src = p.src(box.dataset.id, go, a ? a.href : "");
    if (!src) return;
    const f = document.createElement("iframe");
    f.className = "embed-frame";
    f.src = src;
    f.title = title(box);
    f.dataset.provider = box.dataset.provider;
    // Origin only, never the post's path: YouTube refuses to play with no referrer at all.
    f.referrerPolicy = "strict-origin-when-cross-origin";
    f.setAttribute("sandbox", p.sandbox);
    f.allow = p.allow || "fullscreen";
    const button = box.querySelector(".embed-load");
    button?.remove();
    box.append(f);
    // A keyboard user who pressed the button keeps their place, on the player that replaced it.
    if (button) f.focus();
    frames.push(f);
  };

  // A provider that reports its content height (x, instagram) gets the box resized, only for a
  // message from that frame's window and that provider's origin.
  addEventListener("message", (e) => {
    const f = frames.find((x) => x.contentWindow === e.source);
    const p = f && P[f.dataset.provider];
    if (!p?.height || e.origin !== p.origin) return;
    let d = e.data;
    if (typeof d === "string") {
      try {
        d = JSON.parse(d);
      } catch {
        return;
      }
    }
    const h = Number(p.height(d));
    if (h > 50 && h < 5000) f.parentElement.style.height = `${Math.ceil(h)}px`;
  });

  const mode = cfg.dataset.load;
  const near = mode === "near" && "IntersectionObserver" in window && new IntersectionObserver((seen) => {
    for (const s of seen) {
      if (!s.isIntersecting) continue;
      near.unobserve(s.target);
      show(s.target, false);
    }
  }, { rootMargin: "600px 0px" });

  for (const box of boxes) {
    if (!on.has(box.dataset.provider) || !P[box.dataset.provider]) continue;
    box.dataset.embed = "";
    if (mode === "click") {
      const b = document.createElement("button");
      b.type = "button";
      b.className = "embed-load";
      const name = document.createElement("span");
      name.textContent = title(box);
      const note = document.createElement("small");
      note.textContent = cfg.dataset.tLoad || "";
      b.append(name, note);
      b.addEventListener("click", () => show(box, true), { once: true });
      box.append(b);
    } else if (near) near.observe(box);
    else show(box, false);
  }
})();
