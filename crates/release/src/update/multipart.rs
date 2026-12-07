//! Multipart bodies as a plan: the Worker writes each part's head, then the part's bytes
//! (inline text, or a byte range of the blob streamed from R2), then `\r\n`, and finally the
//! tail. [`Body::len`] is the exact length, for a `FixedLengthStream`. Byte for byte what
//! crates/cli `bundle::multipart` writes.
//!
//! The boundary is the caller's (random, from WebCrypto): parts are streamed, never searched
//! for it, and 128 random bits do not occur by chance in a release's bytes.

use crate::pack::{Asset, Index};

/// Where a part's bytes come from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    Inline(String),
    Blob { offset: u64, length: u64 },
}

impl Source {
    #[must_use]
    pub fn len(&self) -> u64 {
        match self {
            Self::Inline(s) => s.len() as u64,
            Self::Blob { length, .. } => *length,
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    /// `--<boundary>\r\nContent-Disposition: ...\r\nContent-Type: ...\r\n\r\n`.
    pub head: String,
    pub source: Source,
}

/// Written after every part's bytes.
pub const PART_END: &str = "\r\n";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Body {
    /// `multipart/form-data; boundary=<boundary>`.
    pub content_type: String,
    pub parts: Vec<Part>,
    /// `--<boundary>--\r\n`.
    pub tail: String,
}

impl Body {
    /// Total bytes: heads, sources, part ends and tail.
    #[must_use]
    pub fn len(&self) -> u64 {
        let parts: u64 = self
            .parts
            .iter()
            .map(|p| p.head.len() as u64 + p.source.len() + PART_END.len() as u64)
            .sum();
        parts + self.tail.len() as u64
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }

    /// The whole body in memory, the blob parts cut from `blob` (tests, small bodies).
    ///
    /// # Panics
    /// When a blob part lies outside `blob`.
    #[must_use]
    pub fn to_bytes(&self, blob: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        for p in &self.parts {
            out.extend_from_slice(p.head.as_bytes());
            match &p.source {
                Source::Inline(s) => out.extend_from_slice(s.as_bytes()),
                Source::Blob { offset, length } => {
                    out.extend_from_slice(Index::part(blob, *offset, *length));
                }
            }
            out.extend_from_slice(PART_END.as_bytes());
        }
        out.extend_from_slice(self.tail.as_bytes());
        out
    }
}

/// A boundary the Worker may use: 1 to 70 ASCII letters and digits (RFC 2046 allows more;
/// these never need quoting).
#[must_use]
pub fn is_boundary(b: &str) -> bool {
    (1..=70).contains(&b.len()) && b.bytes().all(|c| c.is_ascii_alphanumeric())
}

/// Part names, file names and content types here come from a validated index (hex hashes,
/// checked module names and types), so none holds a quote or a line break.
fn head(boundary: &str, name: &str, filename: Option<&str>, content_type: &str) -> String {
    let file = filename.map_or_else(String::new, |f| format!("; filename=\"{f}\""));
    format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"{file}\r\n\
         Content-Type: {content_type}\r\n\r\n"
    )
}

fn body(boundary: &str, parts: Vec<Part>) -> Body {
    Body {
        content_type: format!("multipart/form-data; boundary={boundary}"),
        parts,
        tail: format!("--{boundary}--\r\n"),
    }
}

/// `POST .../versions`: `metadata` (JSON), then every module (part and file name = module
/// name, the pack's content type), as `blog deploy`'s `send_version`.
#[must_use]
pub fn version_body(index: &Index, metadata: &serde_json::Value, boundary: &str) -> Body {
    let mut parts = vec![Part {
        head: head(boundary, "metadata", None, "application/json"),
        source: Source::Inline(metadata.to_string()),
    }];
    for m in &index.worker.modules {
        parts.push(Part {
            head: head(boundary, &m.name, Some(&m.name), &m.content_type),
            source: Source::Blob {
                offset: m.offset,
                length: m.length,
            },
        });
    }
    body(boundary, parts)
}

/// One `POST .../assets/upload?base64=true` (under the session JWT): each file's base64 from
/// the blob, part and file name = its hash, as `blog deploy`'s `upload_assets`.
#[must_use]
pub fn assets_body(files: &[&Asset], boundary: &str) -> Body {
    let parts = files
        .iter()
        .map(|a| Part {
            head: head(boundary, &a.hash, Some(&a.hash), &a.content_type),
            source: Source::Blob {
                offset: a.offset,
                length: a.length,
            },
        })
        .collect();
    body(boundary, parts)
}

/// The query of the assets upload: the API refuses raw bytes.
pub const ASSETS_QUERY: (&str, &str) = ("base64", "true");
