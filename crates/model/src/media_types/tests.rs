use super::*;

/// A ZIP with empty stored entries named `names`: all the sniffer reads.
fn zip(names: &[&str]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut dir = Vec::new();
    for n in names {
        let at = u32::try_from(out.len()).unwrap();
        out.extend_from_slice(b"PK\x03\x04");
        out.extend_from_slice(&[
            20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ]);
        out.extend_from_slice(&u16::try_from(n.len()).unwrap().to_le_bytes());
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(n.as_bytes());
        dir.extend_from_slice(b"PK\x01\x02");
        dir.extend_from_slice(&[
            20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ]);
        dir.extend_from_slice(&u16::try_from(n.len()).unwrap().to_le_bytes());
        dir.extend_from_slice(&[0; 12]);
        dir.extend_from_slice(&at.to_le_bytes());
        dir.extend_from_slice(n.as_bytes());
    }
    let off = u32::try_from(out.len()).unwrap();
    out.extend_from_slice(&dir);
    out.extend_from_slice(b"PK\x05\x06\0\0\0\0");
    out.extend_from_slice(&u16::try_from(names.len()).unwrap().to_le_bytes());
    out.extend_from_slice(&u16::try_from(names.len()).unwrap().to_le_bytes());
    out.extend_from_slice(&u32::try_from(dir.len()).unwrap().to_le_bytes());
    out.extend_from_slice(&off.to_le_bytes());
    out.extend_from_slice(&[0, 0]);
    out
}

#[test]
fn office_and_plain_zip_are_told_apart_by_entry_names() {
    assert_eq!(
        sniff(&zip(&["[Content_Types].xml", "word/document.xml"])),
        Some(DOCX)
    );
    assert_eq!(
        sniff(&zip(&["[Content_Types].xml", "xl/workbook.xml"])),
        Some(XLSX)
    );
    assert_eq!(
        sniff(&zip(&["[Content_Types].xml", "ppt/presentation.xml"])),
        Some(PPTX)
    );
    assert_eq!(sniff(&zip(&["a.txt", "b/c.txt"])), Some("application/zip"));
    // Office names without the content types part are just a ZIP.
    assert_eq!(sniff(&zip(&["word/document.xml"])), Some("application/zip"));
    assert_eq!(
        sniff(b"PK\x05\x06\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0"),
        Some("application/zip")
    );
}

#[test]
fn a_broken_zip_is_refused() {
    let mut z = zip(&["a.txt"]);
    z.truncate(z.len() - 5);
    assert_eq!(sniff(&z), None);
    assert_eq!(sniff(b"PK\x03\x04 and then nothing"), None);
    // A central directory that points past the file.
    let mut z = zip(&["a.txt"]);
    let n = z.len();
    z[n - 10..n - 6].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(sniff(&z), None);
}

#[test]
fn the_other_types_by_magic_bytes() {
    assert_eq!(sniff(b"%PDF-1.7\n..."), Some("application/pdf"));
    assert_eq!(
        sniff(b"7z\xBC\xAF\x27\x1C\0\x04rest"),
        Some("application/x-7z-compressed")
    );
    assert_eq!(
        sniff(b"Rar!\x1A\x07\x01\0rest"),
        Some("application/vnd.rar")
    );
    assert_eq!(
        sniff(b"8BPS\0\x01\0\0\0\0\0\0"),
        Some("image/vnd.adobe.photoshop")
    );
    assert_eq!(
        sniff(b"\0\0\0\x18ftypisom\0\0\x02\0isomiso2"),
        Some("video/mp4")
    );
    assert_eq!(
        sniff(b"\x1A\x45\xDF\xA3\x9F\x42\x86\x81\x01B\x82\x84webm"),
        Some("video/webm")
    );
    assert_eq!(sniff(b"\x89PNG\r\n\x1a\nrest"), Some("image/png"));
    assert_eq!(
        sniff(b"<?xml version=\"1.0\"?>\n<svg xmlns=\"http://www.w3.org/2000/svg\"/>"),
        Some("image/svg+xml")
    );
    assert_eq!(sniff("a,b\n1,2\n".as_bytes()), Some("text/plain"));
    assert_eq!(sniff("caf\u{e9}\n".as_bytes()), Some("text/plain"));
}

#[test]
fn a_heic_or_mov_is_not_a_video() {
    assert_eq!(sniff(b"\0\0\0\x18ftypheic\0\0\0\0mif1heic"), None);
    assert_eq!(sniff(b"\0\0\0\x14ftypqt  \0\0\0\0qt  "), None);
}

#[test]
fn html_programs_and_binary_junk_are_refused_by_name() {
    for (b, why) in [
        (&b"<!DOCTYPE html><title>x</title>"[..], "html"),
        (b"  \n<script>alert(1)</script>", "html"),
        (b"<HTML><body>", "html"),
        (b"#!/bin/sh\nrm -rf /\n", "script"),
        (b"<?php echo 1;", "script"),
        (b"MZ\x90\0\x03\0\0\0", "program"),
        (b"\x7fELF\x02\x01\x01", "program"),
        (b"\xCF\xFA\xED\xFE\x07\0\0\x01", "program"),
    ] {
        assert_eq!(sniff(b), None, "{why}");
        assert_eq!(refused(b), Some(why));
    }
    assert_eq!(sniff(b"\0\x01\x02\x03 binary"), None);
    assert_eq!(sniff(b""), None);
    assert_eq!(refused(b"hello"), None);
}

#[test]
fn declared_type_must_match() {
    assert!(matches("application/pdf", "application/pdf"));
    assert!(matches("text/plain", "text/csv"));
    assert!(!matches("text/plain", "application/pdf"));
    assert!(!matches("application/zip", DOCX));
    assert!(!matches(DOCX, "application/zip"));
}

#[test]
fn kinds_and_the_table() {
    assert_eq!(kind_of("image/png"), Kind::Picture);
    assert_eq!(kind_of("video/mp4"), Kind::Video);
    assert_eq!(kind_of("application/pdf"), Kind::File);
    assert_eq!(kind_of("image/svg+xml"), Kind::File);
    assert_eq!(kind_of("anything/else"), Kind::File);
    assert!(inline("image/png") && inline("video/webm"));
    assert!(!inline("image/svg+xml") && !inline("application/pdf"));
    let mut seen = std::collections::HashSet::new();
    assert!(
        TYPES
            .iter()
            .all(|t| seen.insert(t.mime) && seen.insert(t.ext))
    );
    // Everything that carries metadata the Worker cannot scrub is off while anonymity is on.
    for m in [
        "application/pdf",
        DOCX,
        XLSX,
        PPTX,
        "video/mp4",
        "video/webm",
        "image/svg+xml",
    ] {
        assert!(!find(m).unwrap().anonymous_ok, "{m}");
    }
    assert!(find("image/png").unwrap().anonymous_ok);
}

#[test]
fn a_zip_holding_a_pdf_first_is_a_zip_and_text_has_a_bound() {
    // The magic at offset 0 decides, not a PDF marker further in.
    let mut padded = b"PK\x03\x04".to_vec();
    padded.extend_from_slice(b"%PDF-1.4 inside");
    assert_eq!(sniff(&zip(&["x%PDF-.txt"])), Some("application/zip"));
    assert_eq!(
        sniff(&padded),
        None,
        "a broken zip is still refused, not called a PDF"
    );
    // Past the text cap nothing is text, so the scan never reads a 20 MiB body.
    assert_eq!(sniff(&vec![b'a'; TEXT_MAX]), Some("text/plain"));
    assert_eq!(sniff(&vec![b'a'; TEXT_MAX + 1]), None);
    // HTML that mentions a PDF marker is HTML, not a PDF.
    assert_eq!(sniff(b"<html>%PDF-</html>"), None);
    assert_eq!(sniff(b"<!-- a --><html>x</html> %PDF-"), None);
    assert_eq!(sniff(b"  \n<div>hello %PDF-1.4</div>"), None);
}

#[test]
fn only_pictures_and_text_pass_anonymity_mode() {
    let ok: Vec<_> = TYPES
        .iter()
        .filter(|t| t.anonymous_ok)
        .map(|t| t.kind.as_str())
        .collect();
    assert!(ok.iter().all(|k| *k == "picture" || *k == "file"));
    for m in [
        "application/zip",
        "application/x-7z-compressed",
        "application/vnd.rar",
    ] {
        assert!(!find(m).unwrap().anonymous_ok, "{m}");
    }
    assert!(find("text/plain").unwrap().anonymous_ok && find("text/csv").unwrap().anonymous_ok);
}
