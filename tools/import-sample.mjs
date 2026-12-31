// A small WordPress export for the screenshots and the WebKit smoke test: `n` posts, and one of each thing the
// import has something to say about. Every title and address is made up.
const OLD = "https://old.example.com";
const C = (s) => `<![CDATA[${s}]]>`;
const TITLES = ["A slow week in the mountains", "Bread, again", "What I read in March", "M\u1ed9t bu\u1ed5i s\u00e1ng \u1edf ch\u1ee3 hoa", "Notes on fixing an old bicycle", "The long way home"];
const ODD = [
  { title: "Letters to my sister", status: "private" },
  { title: "Family recipes, only for us", password: "x" },
  { title: "Something I never finished", status: "draft" },
  { title: "", status: "pending" },
  { title: "About me", type: "page" },
  { title: `A very long title that goes on and on, ${"because somebody once wrote a whole paragraph in the title field, ".repeat(3)}and Donaudampfschifffahrtsgesellschaftskapitaenswitwenversicherung` },
  { title: "Photos from the lake", body: `<!-- wp:gallery --><figure class="wp-block-gallery"><img src="${OLD}/wp-content/uploads/lake-1.jpg" alt=""><img src="${OLD}/wp-content/uploads/lake-2.jpg" alt=""></figure><!-- /wp:gallery -->` },
  { title: "Get in touch", body: 'Write to me here: [contact-form-7 id="12" title="Contact"]' },
  { title: "Useful addresses", body: `<p>See <a href="${OLD}/?p=9999">this one</a> and <a href="${OLD}/category/food/">the food posts</a>.</p>` },
  { title: '<img src=x onerror="alert(1)"> as a title', body: '<table><tr><td colspan="2">One</td></tr><tr><td>Two</td><td>Three</td></tr></table>' },
  { title: "Blue mug", type: "product" },
  { title: "Main menu", type: "nav_menu_item" },
];

/** Drafts that look like posts the mock blog has: they may be here already, or not. */
export const TWINS = [
  { title: "Notes on writing in two languages", name: "notes-on-writing-in-two-languages", status: "draft" },
  { title: "V\u00ec sao t\u00f4i b\u1ecf th\u00f3i quen \u0111\u1ecdc tin bu\u1ed5i s\u00e1ng", name: "bo-doc-tin-buoi-sang", status: "draft" },
];

/** `only`: these and nothing else. */
export function importSample(n, more = [], only) {
  const item = ({ title, type = "post", status = "publish", password = "", body = "<p>Some words.</p>", name = "" }, i) =>
    `<item><title>${C(title)}</title><link>${OLD}/2019/05/post-${i}/</link><dc:creator>mira</dc:creator><content:encoded>${C(body)}</content:encoded><excerpt:encoded>${C("")}</excerpt:encoded>` +
    `<wp:post_id>${i}</wp:post_id><wp:post_date_gmt>2019-05-${String((i % 28) + 1).padStart(2, "0")} 08:00:00</wp:post_date_gmt><wp:post_name>${C(name || `post-${i}`)}</wp:post_name><wp:status>${status}</wp:status>` +
    `<wp:post_type>${type}</wp:post_type><wp:post_password>${password}</wp:post_password><category domain="category" nicename="food">${C("Food")}</category></item>`;
  const items = only ?? [...Array.from({ length: n }, (_, i) => ({ title: `${TITLES[i % TITLES.length]} (${i + 1})`, ...(i % 3 === 1 && { status: "private" }) })), ...ODD, ...more];
  const ns = ["excerpt", "content", "dc", "wp"].map((x) => `xmlns:${x}="http://example.com/${x}/"`).join(" ");
  const text = `<?xml version="1.0" encoding="UTF-8"?><rss version="2.0" ${ns}><channel><title>Old blog</title><link>${OLD}</link><language>en</language><wp:wxr_version>1.2</wp:wxr_version><wp:base_site_url>${OLD}</wp:base_site_url><wp:base_blog_url>${OLD}</wp:base_blog_url>${items.map((x, i) => item(x, i + 1)).join("\n")}</channel></rss>`;
  return { name: "old-blog.WordPress.2019-05-31.xml", mimeType: "text/xml", buffer: Buffer.from(text) };
}
