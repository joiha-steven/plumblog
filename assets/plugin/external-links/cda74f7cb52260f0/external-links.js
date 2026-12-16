// Marks links in the post that leave this site. Settings come from the partial's marker.
(() => {
  const m = document.querySelector("[data-ext-links]");
  const post = document.querySelector("article");
  if (!m || !post) return;
  for (const a of post.querySelectorAll("a[href]")) {
    if (!/^https?:$/.test(a.protocol) || a.origin === location.origin) continue;
    a.dataset.external = "";
    const s = document.createElement("span");
    s.className = "ext-sr";
    s.textContent = ` (${m.dataset.label})`;
    a.append(s);
    if ("newTab" in m.dataset) {
      a.target = "_blank";
      a.rel = [...new Set([...a.relList, "noopener", "noreferrer"])].join(" ");
    }
  }
})();
