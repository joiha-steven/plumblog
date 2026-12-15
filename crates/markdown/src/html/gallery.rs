//! A picture grid: two or more pictures alone in one paragraph (consecutive lines) become one
//! `<ul class="gallery">`. The look is the theme's
//! (core sheet `gallery`); the list gives a screen reader the count, and each link opens the
//! original, so it works without script.

use pulldown_cmark::{Event, Tag, TagEnd};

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
    let mut depth = 0;
    for (j, e) in events.iter().enumerate().skip(i + 1) {
        match e {
            Event::Start(Tag::Image {
                dest_url, title, ..
            }) => {
                depth += 1;
                if depth == 1 {
                    link::safe_url(dest_url, true)?;
                    open = Some(Pic {
                        src: dest_url.to_string(),
                        title: title.to_string(),
                        alt: String::new(),
                    });
                }
            }
            Event::End(TagEnd::Image) => {
                depth -= 1;
                if depth == 0 {
                    pics.extend(open.take());
                }
            }
            Event::Text(t) | Event::Code(t) if depth > 0 => {
                if let Some(p) = open.as_mut() {
                    p.alt.push_str(t);
                }
            }
            Event::SoftBreak | Event::HardBreak if depth == 0 => {}
            Event::Text(t) if depth == 0 && t.trim().is_empty() => {}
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
