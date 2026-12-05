---
slug: a-small-build-script
title: A build script that fits on two screens
excerpt: Tomasz walks through the small Rust program that turns our Markdown files into pages, and the afternoon it deleted the wrong folder.
tags: [software, rust]
series: building-the-workshop-site
series_position: 2
status: published
published_at: 2025-07-03T08:00:00Z
pinned: false
kind: post
cover: build-pipeline
comments: true
---
## What the script has to do

The job is small enough to say in one breath. Read every `.md` file in a folder, split off the header at the top, turn the rest into HTML, wrap it in a page template, and write the result to an output folder. Then copy the photographs across. That is the entire product.

I wrote it in Rust, and I know how that sounds. A grumpy person who dislikes complexity picks a language with a borrow checker. My reason is dull: I wanted one binary that I could copy to Ines's laptop and run without installing anything. It starts, it builds forty-one pages in about 90 milliseconds, and it exits. Nothing is left running.

![A diagram with boxes and arrows from a markdown file to a rendered page to a cache](media:build-pipeline "The whole pipeline: a Markdown file becomes a page once, at build time, and the cache only has to hand it out.")

The diagram above is the whole design. I drew it before writing a line, and it has not changed since.

## Reading a post

Every post starts with a small header between two lines of dashes, holding the title, the date and the tags. I parse it by hand rather than pulling in a library, because the format has six fields and I would like to be able to read my own code in a year.

```rust
struct Post {
    title: String,
    date: String,
    tags: Vec<String>,
    body_html: String,
}

fn parse(source: &str) -> Result<Post, String> {
    let rest = source
        .strip_prefix("---\n")
        .ok_or("post must start with a header")?;
    let (header, body) = rest
        .split_once("\n---\n")
        .ok_or("header is never closed")?;

    let mut title = String::new();
    let mut date = String::new();
    let mut tags = Vec::new();
    for line in header.lines() {
        if let Some(v) = line.strip_prefix("title: ") {
            title = v.to_string();
        } else if let Some(v) = line.strip_prefix("date: ") {
            date = v.to_string();
        } else if let Some(v) = line.strip_prefix("tags: ") {
            tags = v.split(',').map(|t| t.trim().to_string()).collect();
        }
    }
    Ok(Post { title, date, tags, body_html: render(body) })
}
```

The error messages are written for Ines, not for me. When she forgets to close a header, the script tells her the header is never closed and names the file. Earlier I had an `unwrap()` there, and on the first mistake she got a screen of Rust that said nothing about her post. I changed it the same evening.

> [!NOTE]
> The `render` function is not ours. It is a Markdown library with a few options switched on, and I would not write that part again if you paid me. Tables, footnotes and strikethrough are all one line of configuration each.

## Writing the pages

The page template is a text file with three holes in it: title, date, body. I replace the holes with `str::replace`. There is no template engine and so far I have not missed one.

```rust
fn write_page(out: &Path, template: &str, post: &Post) -> std::io::Result<()> {
    let html = template
        .replace("{{title}}", &post.title)
        .replace("{{date}}", &post.date)
        .replace("{{body}}", &post.body_html);
    let name = slugify(&post.title);
    fs::write(out.join(format!("{name}.html")), html)
}
```

One thing I learned the hard way here: the title goes into the page unescaped in that snippet, which is fine for our titles and wrong for anyone else's. The real script escapes it. If you copy this, copy the escaping too.

## The afternoon it deleted the wrong folder

The first version cleaned the output folder before each build, so that a post we had deleted would not linger as a stale page. Sensible. The folder it cleaned came from a command-line argument, and one afternoon I ran the script from the wrong directory with a relative path. It cleaned a folder of Ines's photograph drafts.

I had a backup of the drafts, taken that morning, which is the only reason this post has a calm tone. The fix was small, and it is the part of the script I am proudest of:

```diff
 fn clean(out: &Path) -> std::io::Result<()> {
-    fs::remove_dir_all(out)?;
-    fs::create_dir_all(out)
+    // Only ever delete a folder we made ourselves.
+    let marker = out.join(".built-by-workshop");
+    if out.exists() && !marker.exists() {
+        return Err(std::io::Error::other(
+            "output folder was not made by this script, refusing to clean it",
+        ));
+    }
+    if out.exists() {
+        fs::remove_dir_all(out)?;
+    }
+    fs::create_dir_all(out)?;
+    fs::write(marker, "")
 }
```

The script now writes an empty marker file into the output folder and refuses to delete any folder that does not have one. It is a few lines, and it would have saved me an afternoon of swearing.

## Copying the photographs

Photographs are copied as they are. I resisted the urge to resize them in the build, because image resizing is where small scripts go to become large ones. Ines exports two sizes from her photo software and names them `-small` and `-large`, and the template picks between them. It is manual and it works.

## What it does not do

It does not watch for changes, so I rebuild by hand, which takes a tenth of a second. It does not do incremental builds, since a full build is faster than the check that would decide what to skip. It does not have plugins. When I want a new thing, I open the file and add it.

The whole program is 412 lines including blank ones, and the longest function is the one that writes the gallery. Two screens, if the font is small and the monitor is the big one.

The output folder is what we upload. How we serve it quickly on a free plan, and the measurements behind that claim, are next.
