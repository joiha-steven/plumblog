//! A picture grid: two or more pictures alone in one paragraph (consecutive lines) become one
//! `<ul class="gallery">`. The look is the theme's
//! (core sheet `gallery`); the list gives a screen reader the count, and each link opens the
//! original, so it works without script.

use pulldown_cmark::{Event, Tag, TagEnd};

use super::image::split_size_hint;
use super::{Writer, link};

pub(super) struct Pic {
    src: String,
    title: String,
    alt: String,
}

/// The pictures of the paragraph starting at `events[i]` when it holds only pictures (and the
/// breaks between them): the pictures and the index of the paragraph's end.
fn paragraph_pictures(events: &[Event], i: usize) -> Option<(Vec<Pic>, usize)> {
    let mut pics = Vec::new();
    let mut open: Option<Pic> = None;
    let (mut depth, mut after_image, mut broke) = (0, false, false);
    for (j, e) in events.iter().enumerate().skip(i + 1) {
        match e {
            Event::Start(Tag::Image {
                dest_url, title, ..
            }) => {
                depth += 1;
                if depth == 1 {
                    link::safe_url(dest_url, true)?;
                    // Pictures only: a video draws its own player and link, which a tile's link must not wrap.
                    let src = split_size_hint(dest_url).0;
                    let ext = src.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
                    if matches!(ext.as_str(), "mp4" | "webm") {
                        return None;
                    }
                    // Pictures sit side by side: only a break may separate two of them.
                    if after_image && !broke {
                        return None;
                    }
                    open = Some(Pic {
                        src: src.to_owned(),
                        title: title.to_string(),
                        alt: String::new(),
                    });
                }
            }
            Event::End(TagEnd::Image) => {
                depth -= 1;
                if depth == 0 {
                    pics.extend(open.take());
                    (after_image, broke) = (true, false);
                }
            }
            Event::Text(t) | Event::Code(t) if depth > 0 => {
                if let Some(p) = open.as_mut() {
                    p.alt.push_str(t);
                }
            }
            Event::SoftBreak | Event::HardBreak if depth == 0 => broke = true,
            Event::End(TagEnd::Paragraph) if depth == 0 => return Some((pics, j)),
            _ if depth > 0 => {}
            _ => return None,
        }
    }
    None
}

/// The group a paragraph at `events[i]` is: two or more pictures alone in it, and the index of
/// the paragraph's end. One picture is a figure; a blank line keeps pictures apart.
pub(super) fn group(events: &[Event], i: usize) -> Option<(Vec<Pic>, usize)> {
    let (pics, last) = paragraph_pictures(events, i)?;
    (pics.len() > 1).then_some((pics, last))
}

impl Writer {
    pub(super) fn gallery(&mut self, pics: &[Pic]) {
        self.push("<ul class=\"gallery\">\n");
        for Pic { src, title, alt } in pics {
            self.push("<li><a href=\"");
            self.esc(src);
            // A picture with no description still needs a name for its link: its file name.
            if alt.trim().is_empty() {
                self.push("\" aria-label=\"");
                self.esc(&file_name(src));
            }
            if !title.is_empty() {
                self.push("\" title=\"");
                self.esc(title);
            }
            self.push("\"><img src=\"");
            self.esc(src);
            self.push("\" alt=\"");
            self.esc(alt);
            self.push("\" loading=\"lazy\" decoding=\"async\"></a></li>\n");
        }
        self.push("</ul>\n");
    }
}

/// The file name of an address, `%20` and the like decoded, for a link with no other name.
fn file_name(src: &str) -> String {
    let last = src.rsplit('/').next().unwrap_or(src);
    let last = last.split(['?', '#']).next().unwrap_or(last).as_bytes();
    let digit = |i: usize| last.get(i).and_then(|c| (*c as char).to_digit(16));
    let (mut out, mut i) = (Vec::new(), 0);
    while i < last.len() {
        match (last[i], digit(i + 1), digit(i + 2)) {
            (b'%', Some(h), Some(l)) => {
                out.push(u8::try_from(h * 16 + l).unwrap_or(b'?'));
                i += 3;
            }
            (c, ..) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}
