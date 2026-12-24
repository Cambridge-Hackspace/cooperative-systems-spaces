//! Signing the membership documents on the page (#296).
//!
//! A training step of kind `signature` lists documents from the pool the
//! visitor kiosk already keeps (#256). A member completes it by signing each
//! one -- typing their full name, or drawing a signature -- and the step is
//! complete while every document has a signature that still counts.
//!
//! This module is the part with no database: what a typed name and a drawing
//! must be, how a step says which ways it may be signed, and the rule for
//! whether a signature still counts. Kept free of the server's own types so it
//! can be tested on its own.

use base64::Engine;
use chrono::{DateTime, Duration, Utc};
use uuid::Uuid;

/// The longest a typed name may be, in characters (the column's own limit).
pub const MAX_TYPED_NAME_CHARS: usize = 200;
/// The largest a drawn signature may be, as PNG bytes (the column's limit).
pub const MAX_DRAWING_BYTES: usize = 256 * 1024;

const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";

/// How one signature was made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Typed,
    Drawn,
}

impl Method {
    pub fn as_str(self) -> &'static str {
        match self {
            Method::Typed => "typed",
            Method::Drawn => "drawn",
        }
    }

    pub fn parse(s: &str) -> Option<Method> {
        match s {
            "typed" => Some(Method::Typed),
            "drawn" => Some(Method::Drawn),
            _ => None,
        }
    }
}

/// Which ways a step may be signed: the admin's choice per step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Methods {
    Typed,
    Drawn,
    Either,
}

impl Methods {
    pub fn as_str(self) -> &'static str {
        match self {
            Methods::Typed => "typed",
            Methods::Drawn => "drawn",
            Methods::Either => "either",
        }
    }

    pub fn parse(s: &str) -> Option<Methods> {
        match s {
            "typed" => Some(Methods::Typed),
            "drawn" => Some(Methods::Drawn),
            "either" => Some(Methods::Either),
            _ => None,
        }
    }

    pub fn allows(self, m: Method) -> bool {
        matches!(
            (self, m),
            (Methods::Either, _)
                | (Methods::Typed, Method::Typed)
                | (Methods::Drawn, Method::Drawn)
        )
    }
}

/// The typed name, trimmed, or why it will not do. A name is what a person
/// would write: some letters, no control characters, and not too long.
pub fn check_typed_name(name: &str) -> Result<String, String> {
    let n = name.trim();
    if n.chars().count() < 2 || !n.chars().any(char::is_alphabetic) {
        return Err("Type your full name to sign".to_string());
    }
    if n.chars().count() > MAX_TYPED_NAME_CHARS {
        return Err(format!(
            "A typed name may be at most {MAX_TYPED_NAME_CHARS} characters"
        ));
    }
    if n.chars().any(char::is_control) {
        return Err("A typed name cannot hold line breaks or control characters".to_string());
    }
    Ok(n.to_string())
}

/// A drawn signature as the page sends it -- base64 PNG, with or without a
/// `data:image/png;base64,` prefix -- decoded, or why it will not do.
pub fn decode_drawing(sent: &str) -> Result<Vec<u8>, String> {
    let b64 = sent
        .strip_prefix("data:image/png;base64,")
        .unwrap_or(sent)
        .trim();
    if b64.is_empty() {
        return Err("Draw your signature to sign".to_string());
    }
    // Refused before decoding, so an oversized upload is never held whole.
    if b64.len() > MAX_DRAWING_BYTES / 3 * 4 + 4 {
        return Err(too_big());
    }
    let png = base64::engine::general_purpose::STANDARD
        .decode(b64)
        .map_err(|_| "The drawing did not arrive as a picture; try again".to_string())?;
    if png.len() > MAX_DRAWING_BYTES {
        return Err(too_big());
    }
    if !png.starts_with(PNG_MAGIC) {
        return Err("The drawing did not arrive as a picture; try again".to_string());
    }
    Ok(png)
}

fn too_big() -> String {
    format!(
        "A drawn signature may be at most {} KB",
        MAX_DRAWING_BYTES / 1024
    )
}

/// What the rule needs to know about one document on a step.
#[derive(Debug, Clone)]
pub struct DocTerms {
    pub document_id: Uuid,
    /// The version a member signs now.
    pub current_version: Uuid,
    /// True: a signature to an older version no longer counts.
    pub members_sign_again: bool,
    /// How long a signature lasts; `None` until the wording changes.
    pub agreement_days: Option<i32>,
}

/// What the rule needs to know about one signature.
#[derive(Debug, Clone)]
pub struct SignedFact {
    pub document_id: Uuid,
    pub version_id: Uuid,
    pub signed_at: DateTime<Utc>,
}

/// When a signature to this document stops counting, if it counts at all
/// at `now`: `Some(None)` counts and does not expire, `Some(Some(t))` counts
/// until `t`, `None` does not count.
pub fn counts_until(
    terms: &DocTerms,
    sig: &SignedFact,
    now: DateTime<Utc>,
) -> Option<Option<DateTime<Utc>>> {
    if sig.document_id != terms.document_id {
        return None;
    }
    if terms.members_sign_again && sig.version_id != terms.current_version {
        return None;
    }
    match terms.agreement_days {
        None => Some(None),
        Some(days) => {
            let until = sig.signed_at + Duration::days(i64::from(days));
            (until > now).then_some(Some(until))
        }
    }
}

/// Whether a signing step is complete for a member at `now`, and until when:
/// every document needs a signature that still counts. `None`: incomplete
/// (or a step with no documents, which can never be completed by signing).
/// `Some(until)`: complete, until the soonest of its signatures expires.
pub fn step_complete_until(
    docs: &[DocTerms],
    sigs: &[SignedFact],
    now: DateTime<Utc>,
) -> Option<Option<DateTime<Utc>>> {
    if docs.is_empty() {
        return None;
    }
    let mut soonest: Option<DateTime<Utc>> = None;
    for d in docs {
        // The best signature for this document: one that never expires, else
        // the one that lasts longest.
        let best = sigs
            .iter()
            .filter_map(|s| counts_until(d, s, now))
            .max_by_key(|until| until.map_or(DateTime::<Utc>::MAX_UTC, |t| t))?;
        if let Some(t) = best {
            soonest = Some(soonest.map_or(t, |s| s.min(t)));
        }
    }
    Some(soonest)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn terms(again: bool, days: Option<i32>) -> DocTerms {
        DocTerms {
            document_id: Uuid::from_u128(1),
            current_version: Uuid::from_u128(11),
            members_sign_again: again,
            agreement_days: days,
        }
    }

    fn sig(version: u128, ago_days: i64, now: DateTime<Utc>) -> SignedFact {
        SignedFact {
            document_id: Uuid::from_u128(1),
            version_id: Uuid::from_u128(version),
            signed_at: now - Duration::days(ago_days),
        }
    }

    #[test]
    fn a_typed_name_is_a_name() {
        assert_eq!(check_typed_name("  Ada Okafor ").unwrap(), "Ada Okafor");
        assert!(check_typed_name("").is_err());
        assert!(check_typed_name("A").is_err());
        assert!(check_typed_name("12345").is_err());
        assert!(check_typed_name("Ada\nOkafor").is_err());
        assert!(check_typed_name(&"a".repeat(MAX_TYPED_NAME_CHARS + 1)).is_err());
        assert!(check_typed_name(&"a".repeat(MAX_TYPED_NAME_CHARS)).is_ok());
    }

    #[test]
    fn a_drawing_is_a_png_of_bounded_size() {
        let mut png = PNG_MAGIC.to_vec();
        png.extend_from_slice(&[0u8; 32]);
        let b64 = base64::engine::general_purpose::STANDARD.encode(&png);
        assert_eq!(decode_drawing(&b64).unwrap(), png);
        assert_eq!(
            decode_drawing(&format!("data:image/png;base64,{b64}")).unwrap(),
            png
        );
        assert!(decode_drawing("").is_err());
        assert!(decode_drawing("not base64 at all!").is_err());
        let gif = base64::engine::general_purpose::STANDARD.encode(b"GIF89a....");
        assert!(decode_drawing(&gif).is_err());
        let mut big = PNG_MAGIC.to_vec();
        big.resize(MAX_DRAWING_BYTES + 1, 0);
        let big = base64::engine::general_purpose::STANDARD.encode(&big);
        assert!(decode_drawing(&big).is_err());
        let mut edge = PNG_MAGIC.to_vec();
        edge.resize(MAX_DRAWING_BYTES, 0);
        let edge = base64::engine::general_purpose::STANDARD.encode(&edge);
        assert!(decode_drawing(&edge).is_ok());
    }

    #[test]
    fn methods_allow_what_they_say() {
        assert!(Methods::Either.allows(Method::Typed));
        assert!(Methods::Either.allows(Method::Drawn));
        assert!(Methods::Typed.allows(Method::Typed));
        assert!(!Methods::Typed.allows(Method::Drawn));
        assert!(Methods::Drawn.allows(Method::Drawn));
        assert!(!Methods::Drawn.allows(Method::Typed));
    }

    #[test]
    fn an_old_version_counts_only_when_members_need_not_sign_again() {
        let now = Utc::now();
        assert_eq!(
            counts_until(&terms(true, None), &sig(10, 1, now), now),
            None
        );
        assert_eq!(
            counts_until(&terms(false, None), &sig(10, 1, now), now),
            Some(None)
        );
        assert_eq!(
            counts_until(&terms(true, None), &sig(11, 1, now), now),
            Some(None)
        );
    }

    #[test]
    fn a_period_expires_a_signature() {
        let now = Utc::now();
        let s = sig(11, 30, now);
        assert_eq!(
            counts_until(&terms(true, Some(31)), &s, now),
            Some(Some(s.signed_at + Duration::days(31)))
        );
        assert_eq!(counts_until(&terms(true, Some(30)), &s, now), None);
    }

    #[test]
    fn a_signature_to_another_document_does_not_count() {
        let now = Utc::now();
        let mut s = sig(11, 1, now);
        s.document_id = Uuid::from_u128(2);
        assert_eq!(counts_until(&terms(true, None), &s, now), None);
    }

    #[test]
    fn a_step_needs_every_document_signed() {
        let now = Utc::now();
        let a = terms(true, None);
        let b = DocTerms {
            document_id: Uuid::from_u128(2),
            current_version: Uuid::from_u128(21),
            members_sign_again: true,
            agreement_days: Some(365),
        };
        let on_a = sig(11, 1, now);
        let on_b = SignedFact {
            document_id: Uuid::from_u128(2),
            version_id: Uuid::from_u128(21),
            signed_at: now - Duration::days(5),
        };
        assert_eq!(
            step_complete_until(&[a.clone(), b.clone()], &[on_a.clone()], now),
            None
        );
        assert_eq!(
            step_complete_until(&[a.clone(), b.clone()], &[on_a.clone(), on_b.clone()], now),
            Some(Some(on_b.signed_at + Duration::days(365)))
        );
        assert_eq!(step_complete_until(&[a], &[on_a], now), Some(None));
        assert_eq!(step_complete_until(&[], &[on_b], now), None);
    }

    #[test]
    fn the_longest_lasting_signature_is_the_one_that_counts() {
        let now = Utc::now();
        let t = terms(true, Some(100));
        let older = sig(11, 90, now);
        let newer = sig(11, 10, now);
        assert_eq!(
            step_complete_until(&[t], &[older, newer.clone()], now),
            Some(Some(newer.signed_at + Duration::days(100)))
        );
    }
}
