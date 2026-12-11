INSERT INTO "site" ("id", "content_version", "theme_package", "plugin_packages", "version_mark", "next_due_at") VALUES
(1,44,NULL,NULL,'1 2026-12-11 13:35:32.044',NULL);
INSERT INTO "users" ("id", "login", "slug", "display_name", "bio", "role", "password_hash", "disabled_at", "created_at", "updated_at") VALUES
(1,'sample','sample','Sample','','owner',NULL,NULL,0,0);
INSERT INTO "tags" ("id", "slug", "name", "sort_key", "section_order") VALUES
(1,'tools','tools','ZSSPY 00000 00000',NULL),
(2,'writing','writing','^XMZMRK 0000000 0000000',NULL),
(3,'typography','typography','Z`VSKXAVL` 0000000000 0000000000',NULL),
(4,'reading','reading','XHAFMRK 0000000 0000000',NULL),
(5,'rust','rust','X[YZ 0000 0000',NULL),
(6,'code','code','ESFH 0000 0000',NULL),
(10,'life','life','PMJH 0000 0000',NULL),
(11,'web','web','^HD 000 000',NULL);
INSERT INTO "posts" ("id", "kind", "translation_group", "lang", "slug", "status", "trashed_from", "published_at", "author_id", "title", "markdown", "html", "toc_json", "excerpt", "word_count", "reading_minutes", "pinned", "comments_enabled", "cover_media_id", "series_id", "series_position", "created_at", "updated_at", "version", "client_id", "excerpt_auto", "word_goal") VALUES
(1,'post',1,'en','why-small-tools','published',NULL,1795176000000,1,'Why I keep my tools small','','<p>Every tool I have kept for more than a few years does one job and stays out of the way. The editor opens fast, the notes sync, and the blog shows what I wrote without asking me to think about servers.</p>
<p>When a tool grows past its job, the cost shows up slowly: a slower start, one more setting, a migration nobody asked for. None of these is large on its own. Together they make writing feel like maintenance.</p>
<h2 id="what-small-means">What small means</h2>
<p>Small is not the same as minimal. A small tool can have a lot inside it, as long as the part you touch every day is quiet. Here is the test I use:</p>
<ul>
<li dir="auto">It starts in under a second.</li>
<li dir="auto">I can explain what it does in one sentence.</li>
<li dir="auto">Leaving it is a copy, not a project.</li>
</ul>
<p>The last point matters most. If my words live in files I can read without the tool, I can stay because I want to, not because I have to.</p>
','[{"level":2,"id":"what-small-means","text":"What small means"}]','A blog needs a place to write, a place to read, and nothing that gets in between.',0,1,1,0,NULL,NULL,NULL,1795176000000,1795176000000,1,NULL,0,NULL),
(2,'post',2,'en','reading-on-screens','published',NULL,1790942400000,1,'Reading on screens, done properly','','<p>Most of the reading I do happens on a phone, usually in short stretches. A page that respects that has a comfortable line length, enough space between lines, and text large enough that I never pinch to zoom.<sup class="fnref" id="fnref-1"><a href="#fn-1" role="doc-noteref">1</a></sup></p>
<h2 id="line-length">Line length</h2>
<p>Around sixty to seventy characters per line is easy to follow. Longer lines make the eye lose its place on the way back; shorter lines break the rhythm of a sentence.</p>
<h2 id="line-height">Line height</h2>
<p>Body text wants more space between lines than headings do. Languages with stacked accents, like Vietnamese, need a little more again, or the marks collide with the line above. Phones make this worse, since the text is already small.<sup class="fnref" id="fnref-1-2"><a href="#fn-1" role="doc-noteref">1</a></sup></p>
<div class="table"><table>
<thead>
<tr><th scope="col" dir="auto">Setting</th><th scope="col" dir="auto">Body</th><th scope="col" dir="auto">Headings</th></tr>
</thead>
<tbody>
<tr><td dir="auto">Line height</td><td dir="auto">1.7</td><td dir="auto">1.2</td></tr>
<tr><td dir="auto">Size on phones</td><td dir="auto">17 px</td><td dir="auto">30 px</td></tr>
<tr><td dir="auto">Size on desktops</td><td dir="auto">19 px</td><td dir="auto">38 px</td></tr>
</tbody>
</table></div>
<h2 id="contrast">Contrast</h2>
<p>Near-black on white reads better than pure black, and dark mode looks calmer with off-white text. The difference is small, but over a long article it adds up.<sup class="fnref" id="fnref-2"><a href="#fn-2" role="doc-noteref">2</a></sup></p>
<blockquote>
<p>Typography exists to honor content.</p>
</blockquote>
<section class="footnotes" role="doc-endnotes">
<ol>
<li id="fn-1" dir="auto"><p>Pinch to zoom is a sign the page was designed for a different screen. <a class="fnback" href="#fnref-1" role="doc-backlink">&#8617;&#xFE0E;</a></p>
</li>
<li id="fn-2" dir="auto"><p>Pure white on pure black also blooms on bright screens. <a class="fnback" href="#fnref-2" role="doc-backlink">&#8617;&#xFE0E;</a></p>
</li>
</ol>
</section>
','[{"level":2,"id":"line-length","text":"Line length"},{"level":2,"id":"line-height","text":"Line height"},{"level":2,"id":"contrast","text":"Contrast"}]','Most of the reading I do happens on a phone, usually in short stretches. A page that respects that has a comfortable line length, enough space between lines, and text large enough that I never pinch to zoom. Around sixty to seventy characters per line is easy to follow. Longer lines make the eye lose…',0,1,0,0,NULL,NULL,NULL,1790942400000,1790942400000,1,NULL,1,NULL),
(3,'post',3,'en','a-tiny-http-server','published',NULL,1786708800000,1,'A tiny HTTP handler in Rust','','<p>When a service has a handful of routes, a <code>match</code> on the method and path is easier to read than any router. Here is the shape I keep coming back to:</p>
<div class="code" data-lang="rust" data-digits="1"><pre><code><span class="ln">fn route(method: &amp;str, path: &amp;str) -&gt; (u16, &amp;str) {
</span><span class="ln">    match (method, path) {
</span><span class="ln">        (&quot;GET&quot;, &quot;/healthz&quot;) =&gt; (200, &quot;ok&quot;),
</span><span class="ln">        _ =&gt; (404, &quot;not found&quot;),
</span><span class="ln">    }
</span><span class="ln">}
</span></code></pre></div>
<p>A plain function like this can be tested without starting anything. The runtime only calls it and turns the result into a response.</p>
<h2 id="when-to-stop">When to stop</h2>
<p>Once routes need shared middleware, or paths carry several parameters, a small router earns its place. Until then the match statement is the whole story.</p>
','[{"level":2,"id":"when-to-stop","text":"When to stop"}]','Routing does not need a framework when there are five routes.',0,1,0,0,NULL,NULL,NULL,1786708800000,1786708800000,1,NULL,0,NULL),
(4,'post',4,'en','code-in-many-languages','published',NULL,1784548800000,1,'The same small task in many languages','','<p>A small task makes the shape of a language easy to see. Each example reads a name and prints a greeting.</p>
<div class="code" data-lang="sh" data-digits="1"><pre><code><span class="ln">#!/usr/bin/env bash
</span><span class="ln"># Greet the user named in $NAME, or the shell user.
</span><span class="ln">name=&quot;${NAME:-$USER}&quot;
</span><span class="ln">if [ -n &quot;$name&quot; ]; then
</span><span class="ln">  echo &quot;Hello, $name&quot; | tee -a greet.log
</span><span class="ln">fi
</span><span class="ln">cargo build --release --target wasm32-unknown-unknown
</span></code></pre></div>
<div class="code" data-lang="js" data-digits="1"><pre><code><span class="ln">// Greets after a short wait; `await` keeps it readable.
</span><span class="ln">const wait = (ms) =&gt; new Promise((r) =&gt; setTimeout(r, ms));
</span><span class="ln">export async function greet(name = &quot;world&quot;) {
</span><span class="ln">  await wait(10);
</span><span class="ln">  return `Hello, ${name}!`.replace(/!+$/g, &quot;!&quot;);
</span><span class="ln">}
</span><span class="ln">console.log(await greet(), 3.14, 0xff, null);
</span></code></pre></div>
<div class="code" data-lang="ts" data-digits="1"><pre><code><span class="ln">interface Person { name: string; age?: number }
</span><span class="ln">type Greeter = (p: Person) =&gt; string;
</span><span class="ln">const greet: Greeter = ({ name }) =&gt; `Hello, ${name}`;
</span></code></pre></div>
<div class="code" data-lang="python" data-digits="2"><pre><code><span class="ln">from dataclasses import dataclass
</span><span class="ln">
</span><span class="ln">@dataclass
</span><span class="ln">class Person:
</span><span class="ln">    name: str
</span><span class="ln">    age: int = 0
</span><span class="ln">
</span><span class="ln">def greet(p: Person) -&gt; str:
</span><span class="ln">    &quot;&quot;&quot;Return a greeting.&quot;&quot;&quot;
</span><span class="ln">    return f&quot;Hello, {p.name}&quot; if p.name else &quot;Hello&quot;
</span><span class="ln">
</span><span class="ln">print(greet(Person(&quot;Ada&quot;, 36)), len(range(10)), None, True)
</span></code></pre></div>
<div class="code" data-lang="rust" data-digits="2"><pre><code><span class="ln">#[derive(Debug, Clone)]
</span><span class="ln">struct Person&lt;''a&gt; {
</span><span class="ln">    name: &amp;''a str,
</span><span class="ln">    age: u32,
</span><span class="ln">}
</span><span class="ln">
</span><span class="ln">fn greet(p: &amp;Person&lt;''_&gt;) -&gt; String {
</span><span class="ln">    format!(&quot;Hello, {}&quot;, p.name)
</span><span class="ln">}
</span><span class="ln">
</span><span class="ln">fn main() {
</span><span class="ln">    let ada = Person { name: &quot;Ada&quot;, age: 36 };
</span><span class="ln">    println!(&quot;{} ({})&quot;, greet(&amp;ada), ada.age + 1);
</span><span class="ln">}
</span></code></pre></div>
<div class="code" data-lang="go" data-digits="2"><pre><code><span class="ln">package main
</span><span class="ln">
</span><span class="ln">import &quot;fmt&quot;
</span><span class="ln">
</span><span class="ln">type Person struct {
</span><span class="ln">	Name string
</span><span class="ln">	Age  int
</span><span class="ln">}
</span><span class="ln">
</span><span class="ln">func main() {
</span><span class="ln">	p := Person{Name: &quot;Ada&quot;, Age: 36}
</span><span class="ln">	fmt.Println(&quot;Hello,&quot;, p.Name, len(p.Name))
</span><span class="ln">}
</span></code></pre></div>
<div class="code" data-lang="html" data-digits="1"><pre><code><span class="ln">&lt;!doctype html&gt;
</span><span class="ln">&lt;!-- A tiny page --&gt;
</span><span class="ln">&lt;p class=&quot;greeting&quot; data-name=&quot;Ada&quot;&gt;Hello, &lt;b&gt;Ada&lt;/b&gt; &amp;amp; friends&lt;/p&gt;
</span></code></pre></div>
<div class="code" data-lang="css" data-digits="1"><pre><code><span class="ln">/* Greeting */
</span><span class="ln">.greeting &gt; b:hover {
</span><span class="ln">  color: #8a2d6f;
</span><span class="ln">  margin: 0 auto 1.5rem;
</span><span class="ln">  font: 600 1rem/1.5 var(--font) !important;
</span><span class="ln">}
</span><span class="ln">@media (min-width: 40rem) { .greeting { padding: calc(1em + 2px); } }
</span></code></pre></div>
<div class="code" data-lang="json"><pre><code>{ &quot;name&quot;: &quot;Ada&quot;, &quot;age&quot;: 36, &quot;admin&quot;: false, &quot;tags&quot;: [&quot;math&quot;, null], &quot;ratio&quot;: -1.5e3 }
</code></pre></div>
<div class="code" data-lang="yaml" data-digits="1"><pre><code><span class="ln"># Site config
</span><span class="ln">site:
</span><span class="ln">  title: &quot;Plum Notes&quot;
</span><span class="ln">  per_page: 10
</span><span class="ln">  draft: false
</span><span class="ln">langs: [en, vi]
</span><span class="ln">default: &amp;base
</span><span class="ln">  theme: spring
</span></code></pre></div>
<div class="code" data-lang="toml" data-digits="1"><pre><code><span class="ln"># Site config
</span><span class="ln">[site]
</span><span class="ln">title = &quot;Plum Notes&quot;
</span><span class="ln">per_page = 10
</span><span class="ln">published = 2026-09-05T10:00:00Z
</span><span class="ln">
</span><span class="ln">[[menu]]
</span><span class="ln">label = ''Home''
</span></code></pre></div>
<div class="code" data-lang="sql" data-digits="1"><pre><code><span class="ln">-- Newest published posts
</span><span class="ln">SELECT id, title, published_at
</span><span class="ln">FROM posts
</span><span class="ln">WHERE status = ''published'' AND lang = ''en''
</span><span class="ln">ORDER BY published_at DESC
</span><span class="ln">LIMIT 10;
</span></code></pre></div>
<div class="code" data-lang="markdown" data-digits="1"><pre><code><span class="ln"># A heading
</span><span class="ln">
</span><span class="ln">Some **bold** and *italic* text with `code` and a [link](https://example.com).
</span><span class="ln">
</span><span class="ln">- one
</span><span class="ln">- two
</span><span class="ln">
</span><span class="ln">&gt; A quote.
</span></code></pre></div>
<div class="code" data-lang="diff" data-digits="1"><pre><code><span class="ln">diff --git a/greet.rs b/greet.rs
</span><span class="ln">--- a/greet.rs
</span><span class="ln">+++ b/greet.rs
</span><span class="ln">@@ -1,3 +1,3 @@
</span><span class="ln"> fn greet() {
</span><span class="ln">-    println!(&quot;Hi&quot;);
</span><span class="ln">+    println!(&quot;Hello&quot;);
</span><span class="ln"> }
</span></code></pre></div>
<p>Text after the code stays where it was: highlighting only changes colors.</p>
','[]','Reading a config value and printing a greeting, written the way each language likes it.',0,2,0,0,NULL,NULL,NULL,1784548800000,1784548800000,1,NULL,0,NULL),
(5,'post',5,'en','notes-in-plain-text','published',NULL,1777809600000,1,'Notes in plain text','','<p>I keep notes as plain text files in one folder. Search is fast, backups are a copy, and every editor I have ever used can open them.</p>
<p>The only structure is the file name: a date, then a few words. After eight years there are a few thousand files, and finding one still takes a second.</p>
<ol>
<li dir="auto">One folder, no subfolders.</li>
<li dir="auto">Date first, so the list sorts itself.</li>
<li dir="auto">Links between notes are just file names.</li>
</ol>
','[]','I keep notes as plain text files in one folder. Search is fast, backups are a copy, and every editor I have ever used can open them. The only structure is the file name: a date, then a few words. After eight years there are a few thousand files, and finding one still takes a…',0,1,0,0,NULL,NULL,NULL,1777809600000,1777809600000,1,NULL,1,NULL),
(6,'post',6,'en','slow-mornings','published',NULL,1770811200000,1,'Slow mornings','','<p>For a month I tried writing before opening anything with a screen of notifications. The first week was hard. By the third, the first hour of the day felt longer, in a good way.</p>
<p>Nothing else changed. Same coffee, same desk. The only difference was the order: write first, read later.</p>
','[]','For a month I tried writing before opening anything with a screen of notifications. The first week was hard. By the third, the first hour of the day felt longer, in a good way. Nothing else changed. Same coffee, same desk. The only difference was the order: write first, read later.',0,1,0,0,NULL,NULL,NULL,1770811200000,1770811200000,1,NULL,1,NULL),
(7,'post',7,'en','static-sites-revisited','published',NULL,1762689600000,1,'Static sites, revisited','','<p>Static site generators made blogs fast and cheap to host. They also made writing on a phone nearly impossible, because every post needed a build.</p>
<p>A small server that renders on save and caches the result gives the same speed without the build step. The page is still just HTML when it reaches the reader.</p>
','[]','Static site generators made blogs fast and cheap to host. They also made writing on a phone nearly impossible, because every post needed a build. A small server that renders on save and caches the result gives the same speed without the build step. The page is still just HTML when it reaches the reader.',0,1,0,0,NULL,NULL,NULL,1762689600000,1762689600000,1,NULL,1,NULL),
(8,'post',8,'en','notes-from-da-lat','published',NULL,1755259200000,1,'Notes from Da Lat','','<p>A week in the hills, writing every morning before the fog lifted. The sign at the edge of town reads Đà Lạt, and the road up is called con đường đèo in the guidebook.</p>
<p>Search should find this post whether you type the words with their marks or without them: đường and duong are the same word to a reader, and so are Người Việt and nguoi viet.</p>
','[]','A week in the hills, writing every morning before the fog lifted. The sign at the edge of town reads Đà Lạt, and the road up is called con đường đèo in the guidebook. Search should find this post whether you type the words with their marks or without them: đường and duong are the…',0,1,0,0,NULL,NULL,NULL,1755259200000,1755259200000,1,NULL,1,NULL),
(9,'post',9,'en','first-post','published',NULL,1748779200000,1,'First post','','<p>This is where I will write about the tools I use, the things I read, and the occasional small program. Posts will be short unless they need to be long.</p>
','[]','This is where I will write about the tools I use, the things I read, and the occasional small program. Posts will be short unless they need to be long.',0,1,0,0,NULL,NULL,NULL,1748779200000,1748779200000,1,NULL,1,NULL),
(10,'post',9,'vi','bai-viet-dau-tien','published',NULL,1748606400000,1,'Bai viet dau tien','','<p>Day la noi toi se viet ve cac cong cu toi dung, nhung thu toi doc, va doi khi mot chuong trinh nho.</p>
','[]','Day la noi toi se viet ve cac cong cu toi dung, nhung thu toi doc, va doi khi mot chuong trinh nho.',0,1,0,0,NULL,NULL,NULL,1748606400000,1748606400000,1,NULL,1,NULL);
INSERT INTO "posts_fts" (rowid, "title", "body") VALUES
(1,'Why I keep my tools small',' Every tool I have kept for more than a few years does one job and stays out of the way. The editor opens fast, the notes sync, and the blog shows what I wrote without asking me to think about servers. 
 When a tool grows past its job, the cost shows up slowly: a slower start, one more setting, a migration nobody asked for. None of these is large on its own. Together they make writing feel like maintenance. 
 What small means 
 Small is not the same as minimal. A small tool can have a lot inside it, as long as the part you touch every day is quiet. Here is the test I use: 
 
 It starts in under a second. 
 I can explain what it does in one sentence. 
 Leaving it is a copy, not a project. 
 
 The last point matters most. If my words live in files I can read without the tool, I can stay because I want to, not because I have to. 
'),
(2,'Reading on screens, done properly',' Most of the reading I do happens on a phone, usually in short stretches. A page that respects that has a comfortable line length, enough space between lines, and text large enough that I never pinch to zoom.  1   
 Line length 
 Around sixty to seventy characters per line is easy to follow. Longer lines make the eye lose its place on the way back; shorter lines break the rhythm of a sentence. 
 Line height 
 Body text wants more space between lines than headings do. Languages with stacked accents, like Vietnamese, need a little more again, or the marks collide with the line above. Phones make this worse, since the text is already small.  1   
  
 
  Setting  Body  Headings  
 
 
  Line height  1.7  1.2  
  Size on phones  17 px  30 px  
  Size on desktops  19 px  38 px  
 
  
 Contrast 
 Near-black on white reads better than pure black, and dark mode looks calmer with off-white text. The difference is small, but over a long article it adds up.  2   
 
 Typography exists to honor content. 
 
 
 
  Pinch to zoom is a sign the page was designed for a different screen.  &#8617;&#xFE0E;  
 
  Pure white on pure black also blooms on bright screens.  &#8617;&#xFE0E;  
 
 
 
'),
(3,'A tiny HTTP handler in Rust',' When a service has a handful of routes, a  match  on the method and path is easier to read than any router. Here is the shape I keep coming back to: 
    fn route(method: &str, path: &str) -> (u16, &str) {
      match (method, path) {
          ("GET", "/healthz") => (200, "ok"),
          _ => (404, "not found"),
      }
  }
    
 A plain function like this can be tested without starting anything. The runtime only calls it and turns the result into a response. 
 When to stop 
 Once routes need shared middleware, or paths carry several parameters, a small router earns its place. Until then the match statement is the whole story. 
'),
(4,'The same small task in many languages',' A small task makes the shape of a language easy to see. Each example reads a name and prints a greeting. 
    #!/usr/bin/env bash
  # Greet the user named in $NAME, or the shell user.
  name="${NAME:-$USER}"
  if [ -n "$name" ]; then
    echo "Hello, $name" | tee -a greet.log
  fi
  cargo build --release --target wasm32-unknown-unknown
    
    // Greets after a short wait; `await` keeps it readable.
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  export async function greet(name = "world") {
    await wait(10);
    return `Hello, ${name}!`.replace(/!+$/g, "!");
  }
  console.log(await greet(), 3.14, 0xff, null);
    
    interface Person { name: string; age?: number }
  type Greeter = (p: Person) => string;
  const greet: Greeter = ({ name }) => `Hello, ${name}`;
    
    from dataclasses import dataclass
  
  @dataclass
  class Person:
      name: str
      age: int = 0
  
  def greet(p: Person) -> str:
      """Return a greeting."""
      return f"Hello, {p.name}" if p.name else "Hello"
  
  print(greet(Person("Ada", 36)), len(range(10)), None, True)
    
    #[derive(Debug, Clone)]
  struct Person<''a> {
      name: &''a str,
      age: u32,
  }
  
  fn greet(p: &Person<''_>) -> String {
      format!("Hello, {}", p.name)
  }
  
  fn main() {
      let ada = Person { name: "Ada", age: 36 };
      println!("{} ({})", greet(&ada), ada.age + 1);
  }
    
    package main
  
  import "fmt"
  
  type Person struct {
  	Name string
  	Age  int
  }
  
  func main() {
  	p := Person{Name: "Ada", Age: 36}
  	fmt.Println("Hello,", p.Name, len(p.Name))
  }
    
    <!doctype html>
  <!-- A tiny page -->
  <p class="greeting" data-name="Ada">Hello, <b>Ada</b> &amp; friends</p>
    
    /* Greeting */
  .greeting > b:hover {
    color: #8a2d6f;
    margin: 0 auto 1.5rem;
    font: 600 1rem/1.5 var(--font) !important;
  }
  @media (min-width: 40rem) { .greeting { padding: calc(1em + 2px); } }
    
   { "name": "Ada", "age": 36, "admin": false, "tags": ["math", null], "ratio": -1.5e3 }
   
    # Site config
  site:
    title: "Plum Notes"
    per_page: 10
    draft: false
  langs: [en, vi]
  default: &base
    theme: spring
    
    # Site config
  [site]
  title = "Plum Notes"
  per_page = 10
  published = 2026-09-05T10:00:00Z
  
  [[menu]]
  label = ''Home''
    
    -- Newest published posts
  SELECT id, title, published_at
  FROM posts
  WHERE status = ''published'' AND lang = ''en''
  ORDER BY published_at DESC
  LIMIT 10;
    
    # A heading
  
  Some **bold** and *italic* text with `code` and a [link](https://example.com).
  
  - one
  - two
  
  > A quote.
    
    diff --git a/greet.rs b/greet.rs
  --- a/greet.rs
  +++ b/greet.rs
  @@ -1,3 +1,3 @@
   fn greet() {
  -    println!("Hi");
  +    println!("Hello");
   }
    
 Text after the code stays where it was: highlighting only changes colors. 
'),
(5,'Notes in plain text',' I keep notes as plain text files in one folder. Search is fast, backups are a copy, and every editor I have ever used can open them. 
 The only structure is the file name: a date, then a few words. After eight years there are a few thousand files, and finding one still takes a second. 
 
 One folder, no subfolders. 
 Date first, so the list sorts itself. 
 Links between notes are just file names. 
 
'),
(6,'Slow mornings',' For a month I tried writing before opening anything with a screen of notifications. The first week was hard. By the third, the first hour of the day felt longer, in a good way. 
 Nothing else changed. Same coffee, same desk. The only difference was the order: write first, read later. 
'),
(7,'Static sites, revisited',' Static site generators made blogs fast and cheap to host. They also made writing on a phone nearly impossible, because every post needed a build. 
 A small server that renders on save and caches the result gives the same speed without the build step. The page is still just HTML when it reaches the reader. 
'),
(8,'Notes from Da Lat',' A week in the hills, writing every morning before the fog lifted. The sign at the edge of town reads Dà Lạt, and the road up is called con dường dèo in the guidebook. 
 Search should find this post whether you type the words with their marks or without them: dường and duong are the same word to a reader, and so are Người Việt and nguoi viet. 
'),
(9,'First post',' This is where I will write about the tools I use, the things I read, and the occasional small program. Posts will be short unless they need to be long. 
'),
(10,'Bai viet dau tien',' Day la noi toi se viet ve cac cong cu toi dung, nhung thu toi doc, va doi khi mot chuong trinh nho. 
');
