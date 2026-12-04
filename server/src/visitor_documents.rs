//! The documents a visitor reads and agrees to at the visitor kiosk (#256).
//!
//! Admins write each document as Markdown. Every save is a new, immutable
//! version (`visitor_document_versions`), so what a visitor agreed to can
//! always be shown exactly. This module is the part with no database: the
//! rules for a document's name and text, rendering it, and the digest a visit
//! records with the version it agreed to.
//!
//! Kept free of the server's own types so it can be compiled and tested on
//! its own: it needs only `comrak`, `sha2` and `hex`.

use comrak::{markdown_to_html, Options};
use sha2::{Digest, Sha256};

/// The longest a title may be, in characters.
pub const MAX_TITLE_CHARS: usize = 200;
/// The longest a document's Markdown may be, in bytes: a waiver is a few
/// pages, not a book.
pub const MAX_BODY_BYTES: usize = 64 * 1024;
/// The longest an agreement may be said to last, in days: ten years.
pub const MAX_AGREEMENT_DAYS: i32 = 3650;

/// What a visitor is asked about a document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The visitor must agree to go on.
    Required,
    /// The visitor answers yes or no, and either is a valid answer.
    Choice,
    /// Shown, with nothing asked: the security-photo notice, say.
    Notice,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Required => "required",
            Kind::Choice => "choice",
            Kind::Notice => "notice",
        }
    }

    pub fn parse(s: &str) -> Option<Kind> {
        match s {
            "required" => Some(Kind::Required),
            "choice" => Some(Kind::Choice),
            "notice" => Some(Kind::Notice),
            _ => None,
        }
    }
}

/// Why a document, or a version of it, will not do: said to the admin
/// writing it.
pub fn check_slug(slug: &str) -> Result<(), String> {
    let ok = !slug.is_empty()
        && slug.len() <= 64
        && slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
        && slug
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
    if ok {
        Ok(())
    } else {
        Err(
            "A document's name must be 1-64 of a-z, 0-9, _ and -, starting with a letter or digit"
                .to_string(),
        )
    }
}

/// The title, trimmed, or why it will not do.
pub fn check_title(title: &str) -> Result<String, String> {
    let t = title.trim();
    if t.is_empty() {
        return Err("A document needs a title".to_string());
    }
    if t.chars().count() > MAX_TITLE_CHARS {
        return Err(format!(
            "A title may be at most {MAX_TITLE_CHARS} characters"
        ));
    }
    Ok(t.to_string())
}

/// Why the Markdown will not do, if it will not.
pub fn check_body(markdown: &str) -> Result<(), String> {
    if markdown.trim().is_empty() {
        return Err("A document needs some text".to_string());
    }
    if markdown.len() > MAX_BODY_BYTES {
        return Err(format!(
            "A document may be at most {} KB of text",
            MAX_BODY_BYTES / 1024
        ));
    }
    Ok(())
}

/// Why the agreement period will not do, if it will not. `None` is valid:
/// an agreement lasts until the wording changes.
pub fn check_agreement_days(days: Option<i32>) -> Result<(), String> {
    match days {
        Some(d) if !(1..=MAX_AGREEMENT_DAYS).contains(&d) => Err(format!(
            "An agreement may last 1-{MAX_AGREEMENT_DAYS} days, or until the wording changes"
        )),
        _ => Ok(()),
    }
}

/// The Markdown as the kiosk shows it.
///
/// comrak's default options, as the wiki renders with (`pages.rs`): raw HTML
/// in the Markdown is not passed through, so a document can never carry
/// script to the kiosk or an admin's preview. Both show this HTML with
/// `v-html`, which `frontend/tests/structure/markdown-rendering.spec.ts`
/// lists and justifies on exactly that ground.
pub fn render(markdown: &str) -> String {
    markdown_to_html(markdown, &Options::default())
}

/// The digest of what a visitor is shown: the title and the rendered text,
/// with a version tag so the scheme can change without an old digest ever
/// matching a new one.
///
/// A visit records this beside the version it agreed to. Anyone can check a
/// visit against the version it names by digesting the stored title and HTML
/// again, and against what the kiosk was served by digesting that.
pub fn digest(title: &str, html: &str) -> String {
    let mut h = Sha256::new();
    h.update(b"css-visitor-document-v1\0");
    h.update((title.len() as u64).to_be_bytes());
    h.update(title.as_bytes());
    h.update((html.len() as u64).to_be_bytes());
    h.update(html.as_bytes());
    hex::encode(h.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs() {
        for good in [
            "waiver",
            "guest-expectations",
            "photo_notice",
            "a",
            "0rules",
        ] {
            assert_eq!(check_slug(good), Ok(()), "{good}");
        }
        let longest = "a".repeat(64);
        assert_eq!(check_slug(&longest), Ok(()));
        for bad in [
            "", "-waiver", "_x", "Waiver", "wai ver", "waiver!", "w\u{e9}",
        ] {
            assert!(check_slug(bad).is_err(), "{bad:?} was accepted");
        }
        assert!(check_slug(&"a".repeat(65)).is_err());
    }

    #[test]
    fn titles_are_trimmed_and_bounded() {
        assert_eq!(
            check_title("  Liability waiver \n"),
            Ok("Liability waiver".to_string())
        );
        assert!(check_title("   ").is_err());
        // Counted in characters, not bytes: 200 two-byte letters fit.
        assert!(check_title(&"\u{e9}".repeat(MAX_TITLE_CHARS)).is_ok());
        assert!(check_title(&"a".repeat(MAX_TITLE_CHARS + 1)).is_err());
    }

    #[test]
    fn bodies_are_bounded() {
        assert!(check_body("You agree to...").is_ok());
        assert!(check_body(" \n\t").is_err());
        assert!(check_body(&"a".repeat(MAX_BODY_BYTES)).is_ok());
        assert!(check_body(&"a".repeat(MAX_BODY_BYTES + 1)).is_err());
    }

    #[test]
    fn agreement_periods() {
        assert!(check_agreement_days(None).is_ok());
        assert!(check_agreement_days(Some(1)).is_ok());
        assert!(check_agreement_days(Some(MAX_AGREEMENT_DAYS)).is_ok());
        for bad in [0, -1, MAX_AGREEMENT_DAYS + 1] {
            assert!(check_agreement_days(Some(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn kinds_round_trip() {
        for k in [Kind::Required, Kind::Choice, Kind::Notice] {
            assert_eq!(Kind::parse(k.as_str()), Some(k));
        }
        assert_eq!(Kind::parse("Required"), None);
        assert_eq!(Kind::parse(""), None);
    }

    #[test]
    fn markdown_renders_without_passing_raw_html_through() {
        let html = render(
            "# Rules\n\nBe **kind**.\n\n<script>alert(1)</script>\n\n<b onclick=\"x\">hi</b>",
        );
        assert!(html.contains("<h1>Rules</h1>"), "{html}");
        assert!(html.contains("<strong>kind</strong>"), "{html}");
        assert!(
            !html.contains("<script"),
            "raw HTML reached the page: {html}"
        );
        assert!(
            !html.contains("onclick"),
            "raw HTML reached the page: {html}"
        );
    }

    #[test]
    fn the_digest_covers_title_and_text_and_nothing_else() {
        let d = digest("Waiver", "<p>You agree.</p>\n");
        assert_eq!(d.len(), 64);
        assert!(d
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()));
        assert_eq!(
            d,
            digest("Waiver", "<p>You agree.</p>\n"),
            "not deterministic"
        );
        assert_ne!(
            d,
            digest("Waiver ", "<p>You agree.</p>\n"),
            "the title is not covered"
        );
        assert_ne!(
            d,
            digest("Waiver", "<p>You agree!</p>\n"),
            "the text is not covered"
        );
        // The lengths keep a title's end from sliding into the text.
        assert_ne!(digest("ab", "c"), digest("a", "bc"));
    }

    // The digest is a published scheme: a visit stores it, and anyone may
    // check one by hand. Pinned to a value computed apart from this module
    // (Python's hashlib, below), so a change to the scheme cannot pass by
    // agreeing with itself.
    //
    //   import hashlib, struct
    //   t, h = b"Waiver", b"<p>You agree.</p>\n"
    //   hashlib.sha256(b"css-visitor-document-v1\0" + struct.pack(">Q", len(t)) + t
    //                  + struct.pack(">Q", len(h)) + h).hexdigest()
    #[test]
    fn the_digest_scheme_is_pinned() {
        assert_eq!(digest("Waiver", "<p>You agree.</p>\n"), PINNED);
    }
    const PINNED: &str = "53d63405f6579815ef9c3bed7160364f29b7331b1b1aa17eb18c5fba634c2d3a";
}
