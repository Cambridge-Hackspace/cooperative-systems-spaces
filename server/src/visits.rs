//! A visit at the visitor kiosk (#256): the rules with no database.
//!
//! What a visitor submits is checked here against the documents the kiosk
//! was serving -- every current document answered once, at the version and
//! digest it is now, and answered the way its kind allows -- and what they
//! drew is sealed before it is stored, so a database read or a backup never
//! shows anyone's signature.
//!
//! Kept free of the server's own types so it can be compiled and tested on
//! its own: it needs only `chacha20poly1305`, `hex` and `rand_core`.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use rand_core::{OsRng, RngCore};

/// The longest a visitor's or guardian's name may be, in characters.
pub const MAX_NAME_CHARS: usize = 120;
/// The largest security photo accepted, in bytes. The kiosk scales its
/// picture down before sending it; this is the ceiling, not the aim.
pub const MAX_PHOTO_BYTES: usize = 512 * 1024;

/// The largest drawn signature accepted, in bytes. A signature pad's PNG at
/// kiosk size is a few tens of kilobytes.
pub const MAX_SIGNATURE_BYTES: usize = 256 * 1024;

const PNG_MAGIC: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

/// Why a visit will not do, said to the visitor at the kiosk -- or, for
/// `Stale`, to the kiosk, which reloads the documents and asks again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VisitError {
    /// The documents changed since the kiosk loaded them.
    Stale,
    /// Something the visitor must fix, in words for them.
    Invalid(String),
}

/// A document as the kiosk is serving it now: its current version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Current {
    pub document_id: uuid::Uuid,
    pub version_id: uuid::Uuid,
    pub sha256: String,
    pub kind: String,
    pub title: String,
}

/// An answer the kiosk sent: which version it showed, the digest of what it
/// showed, and the answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Submitted {
    pub version_id: uuid::Uuid,
    pub sha256: String,
    pub answer: String,
}

/// An answer, checked, ready to be recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Agreement {
    pub document_id: uuid::Uuid,
    pub version_id: uuid::Uuid,
    pub sha256: String,
    pub answer: &'static str,
    /// The earlier visit this was carried from; `None` when answered now.
    pub carried_from: Option<uuid::Uuid>,
}

/// An agreement a recognized member made at an earlier visit to the version
/// now current, still within its document's agreement period (part 4a).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prior {
    pub version_id: uuid::Uuid,
    pub answer: String,
    pub visit_id: uuid::Uuid,
}

/// What a visitor may answer, by kind of document. Held to the CHECK on
/// `visit_agreements.answer` by `checks/tests/text_check_vocabularies_match.rs`.
pub mod answer {
    /// To a `required` document: the only answer that lets them in.
    pub const AGREED: &str = "agreed";
    /// To a `choice` document.
    pub const YES: &str = "yes";
    pub const NO: &str = "no";
    /// To a `notice`: it was put in front of them.
    pub const SHOWN: &str = "shown";
    pub const ALL: [&str; 4] = [AGREED, YES, NO, SHOWN];
}

/// What a sealed blob of a visit is. Held to the CHECK on
/// `visit_media.kind` by `checks/tests/text_check_vocabularies_match.rs`.
pub mod media_kind {
    /// What the visitor, or for a minor their guardian, drew.
    pub const SIGNATURE: &str = "signature";
    /// The security photo (part 3).
    pub const PHOTO: &str = "photo";
    pub const ALL: [&str; 2] = [SIGNATURE, PHOTO];
}

/// How the security photo went (part 3). Held to the CHECK on
/// `visits.photo_status` by `checks/tests/text_check_vocabularies_match.rs`.
/// NULL on a visit at a kiosk that does not take photos.
pub mod photo_status {
    /// Taken, and stored sealed.
    pub const TAKEN: &str = "taken";
    /// The visitor's browser, or the person at it, refused the camera.
    pub const DENIED: &str = "denied";
    /// No camera, or none that would start.
    pub const UNAVAILABLE: &str = "unavailable";
    pub const ALL: [&str; 3] = [TAKEN, DENIED, UNAVAILABLE];
}

/// Check what came with a visit about the photo against whether its kiosk
/// takes one. Returns the status to record. A visit is never refused for
/// want of a camera, but a photo is never kept from a kiosk that does not
/// announce one, and a status must say what happened.
pub fn check_photo(
    takes_photos: bool,
    status: Option<&str>,
    photo: Option<&[u8]>,
) -> Result<Option<&'static str>, VisitError> {
    if !takes_photos {
        return match (status, photo) {
            (None, None) => Ok(None),
            _ => Err(VisitError::Invalid(
                "This kiosk does not take photos".to_string(),
            )),
        };
    }
    let Some(status) = photo_status::ALL.iter().find(|s| Some(**s) == status) else {
        return Err(VisitError::Invalid(
            "The kiosk must say how the photo went".to_string(),
        ));
    };
    match (*status, photo) {
        (photo_status::TAKEN, Some(jpeg)) => {
            if jpeg.len() < 3 || jpeg[..3] != [0xff, 0xd8, 0xff] {
                return Err(VisitError::Invalid("The photo is not a JPEG".to_string()));
            }
            if jpeg.len() > MAX_PHOTO_BYTES {
                return Err(VisitError::Invalid("The photo is too large".to_string()));
            }
            Ok(Some(photo_status::TAKEN))
        }
        (photo_status::TAKEN, None) => Err(VisitError::Invalid(
            "The photo said to be taken was not sent".to_string(),
        )),
        (other, None) => Ok(Some(other)),
        (_, Some(_)) => Err(VisitError::Invalid(
            "A photo came with a visit that says none was taken".to_string(),
        )),
    }
}

/// Check the answers against the documents being served: one for each, at
/// its current version and digest, of a kind it allows. Returned in the
/// order of `current`.
pub fn check_answers(
    current: &[Current],
    submitted: &[Submitted],
) -> Result<Vec<Agreement>, VisitError> {
    check_answers_carrying(current, submitted, &[])
}

/// [`check_answers`], for a recognized member: a document they agreed to at
/// its current version, within its period (`priors`), is carried rather than
/// asked again -- unless the kiosk asked it anyway, when the answer given now
/// is the one recorded. Everything else is as for anyone.
pub fn check_answers_carrying(
    current: &[Current],
    submitted: &[Submitted],
    priors: &[Prior],
) -> Result<Vec<Agreement>, VisitError> {
    if current.is_empty() {
        return Err(VisitError::Invalid(
            "The visitor kiosk has no documents yet; ask a member".to_string(),
        ));
    }
    let mut out = Vec::with_capacity(current.len());
    for doc in current {
        let mine: Vec<&Submitted> = submitted
            .iter()
            .filter(|s| s.version_id == doc.version_id)
            .collect();
        let s = match mine.as_slice() {
            [one] => *one,
            [] => {
                let Some(prior) = priors.iter().find(|p| p.version_id == doc.version_id) else {
                    return Err(VisitError::Stale);
                };
                let Some(answer) = answer::ALL.iter().find(|a| **a == prior.answer) else {
                    return Err(VisitError::Stale);
                };
                out.push(Agreement {
                    document_id: doc.document_id,
                    version_id: doc.version_id,
                    sha256: doc.sha256.clone(),
                    answer,
                    carried_from: Some(prior.visit_id),
                });
                continue;
            }
            _ => {
                return Err(VisitError::Invalid(format!(
                    "{} was answered twice",
                    doc.title
                )))
            }
        };
        if s.sha256 != doc.sha256 {
            return Err(VisitError::Stale);
        }
        let allowed: &[&'static str] = match doc.kind.as_str() {
            "required" => &[answer::AGREED],
            "choice" => &[answer::YES, answer::NO],
            "notice" => &[answer::SHOWN],
            _ => &[],
        };
        let Some(answer) = allowed.iter().find(|a| **a == s.answer) else {
            return Err(VisitError::Invalid(if doc.kind == "required" {
                format!("You need to agree to {} to come in", doc.title)
            } else {
                format!("{} needs an answer", doc.title)
            }));
        };
        out.push(Agreement {
            document_id: doc.document_id,
            version_id: doc.version_id,
            sha256: doc.sha256.clone(),
            answer,
            carried_from: None,
        });
    }
    // An answer to a version the kiosk is not serving: the kiosk is out of date.
    let answered_now = out.iter().filter(|a| a.carried_from.is_none()).count();
    if submitted.len() != answered_now {
        return Err(VisitError::Stale);
    }
    Ok(out)
}

/// The name, trimmed, or why it will not do.
pub fn check_name(name: &str, whose: &str) -> Result<String, VisitError> {
    let n = name.trim();
    if n.is_empty() {
        return Err(VisitError::Invalid(format!("Please give {whose} name")));
    }
    if n.chars().count() > MAX_NAME_CHARS || n.chars().any(char::is_control) {
        return Err(VisitError::Invalid(format!(
            "A name may be at most {MAX_NAME_CHARS} letters, with no line breaks"
        )));
    }
    Ok(n.to_string())
}

/// What a space does when a visitor says they are under 18.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Minors {
    /// A parent or guardian signs for them.
    Guardian,
    /// They may not sign in at the kiosk.
    Refuse,
}

impl Minors {
    pub fn parse(s: &str) -> Option<Minors> {
        match s {
            "guardian" => Some(Minors::Guardian),
            "refuse" => Some(Minors::Refuse),
            _ => None,
        }
    }
}

/// Who signs: the visitor, or for a minor their guardian, by name. `None`
/// for the visitor themselves.
pub fn check_minor(
    policy: Minors,
    minor: bool,
    guardian_name: Option<&str>,
    refusal: &str,
) -> Result<Option<String>, VisitError> {
    match (minor, policy) {
        (false, _) => Ok(None),
        (true, Minors::Refuse) => Err(VisitError::Invalid(refusal.to_string())),
        (true, Minors::Guardian) => {
            check_name(guardian_name.unwrap_or(""), "your parent or guardian's").map(Some)
        }
    }
}

/// A drawn signature: a PNG, of a size a signature pad makes.
pub fn check_signature(png: &[u8]) -> Result<(), VisitError> {
    if png.len() < PNG_MAGIC.len() || &png[..PNG_MAGIC.len()] != PNG_MAGIC {
        return Err(VisitError::Invalid("Please sign in the box".to_string()));
    }
    if png.len() > MAX_SIGNATURE_BYTES {
        return Err(VisitError::Invalid(
            "That signature is too large; please sign again".to_string(),
        ));
    }
    Ok(())
}

/// What became of a card registration at a kiosk (part 4b). Held to the
/// CHECK on `kiosk_card_registrations.outcome` by
/// `checks/tests/text_check_vocabularies_match.rs`.
pub mod card_registration_outcome {
    /// The card is the member's now.
    pub const REGISTERED: &str = "registered";
    /// The card already belongs to an account -- which is not said.
    pub const TAKEN: &str = "taken";
    pub const ALL: [&str; 2] = [REGISTERED, TAKEN];
}

/// What a pass's QR code says: this prefix and the pass's secret.
pub const PASS_PREFIX: &str = "csspass:";

/// A new secret for a claim or a pass: 32 random bytes, URL-safe base64. It
/// is shown or printed once and stored only as [`token_hash`].
pub fn new_token() -> String {
    use base64::Engine as _;
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// How a claim or pass secret is stored: SHA-256, hex. Lookup is by this,
/// so a database read hands nobody a working link or pass. A KDF would buy
/// nothing for 256 random bits (see `tokens.rs`).
pub fn token_hash(token: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(token.as_bytes()))
}

/// The secret in what a pass's QR code says, or `None` for anything that is
/// not a pass.
pub fn parse_pass(code: &str) -> Option<&str> {
    let secret = code.trim().strip_prefix(PASS_PREFIX)?;
    (secret.len() == 43
        && secret
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'))
    .then_some(secret)
}

/// Whether a kiosk asks the member being visited to tap their card (part
/// 4a). Held to the CHECK on `visitor_kiosks.host_tap` by
/// `checks/tests/text_check_vocabularies_match.rs`.
pub mod host_tap {
    pub const OFF: &str = "off";
    pub const OPTIONAL: &str = "optional";
    pub const REQUIRED: &str = "required";
    pub const ALL: [&str; 3] = [OFF, OPTIONAL, REQUIRED];
}

/// What a name label can be printed with (part 7): the keys of the values
/// sent to BAM!, whose template binds them as `{{value.<key>}}`.
pub mod label_value {
    /// The visitor's name as they gave it.
    pub const NAME: &str = "name";
    /// Its first word.
    pub const FIRST_NAME: &str = "first_name";
    /// The kiosk's name.
    pub const KIOSK: &str = "kiosk";
    /// The day, YYYY-MM-DD, in the space's own time zone.
    pub const DATE: &str = "date";
    /// The time, 12-hour, in the space's own time zone.
    pub const TIME: &str = "time";
    pub const ALL: [&str; 5] = [NAME, FIRST_NAME, KIOSK, DATE, TIME];
}

/// The values a name label is printed with, for the keys asked for. A key
/// that is not one of [`label_value::ALL`] is left out; the configuration is
/// checked against that list at boot.
pub fn label_values(
    keys: &[String],
    name: &str,
    kiosk: &str,
    at: chrono::NaiveDateTime,
) -> std::collections::BTreeMap<String, String> {
    keys.iter()
        .filter_map(|k| {
            let v = match k.as_str() {
                label_value::NAME => name.to_string(),
                label_value::FIRST_NAME => {
                    name.split_whitespace().next().unwrap_or(name).to_string()
                }
                label_value::KIOSK => kiosk.to_string(),
                label_value::DATE => at.format("%Y-%m-%d").to_string(),
                label_value::TIME => at.format("%-I:%M %p").to_string(),
                _ => return None,
            };
            Some((k.clone(), v))
        })
        .collect()
}

/// Why a visit was removed. Held to the CHECK on `visit_tombstones.reason`
/// by `checks/tests/text_check_vocabularies_match.rs`.
pub mod tombstone_reason {
    /// Kept for as long as `[visitors] keep_visits` says, and no longer.
    pub const RETENTION: &str = "retention";
    pub const ALL: [&str; 1] = [RETENTION];
}

/// How long something is kept (part 5): a whole number and a unit -- `365d`,
/// `12h`, `30m`, `45s` -- or empty, for forever. Days are what a space will
/// write; the smaller units are there so a test can watch the sweep work
/// without waiting a day.
pub fn parse_retention(s: &str) -> Result<Option<chrono::Duration>, String> {
    let s = s.trim();
    if s.is_empty() {
        return Ok(None);
    }
    let bad = || {
        format!("{s:?} is not a retention: write it as 365d, 12h, 30m or 45s, or leave it empty to keep forever")
    };
    let (number, unit) = s.split_at(s.len() - 1);
    let n: i64 = number.parse().map_err(|_| bad())?;
    if n < 0 || n > 36_500 * 86_400 {
        return Err(bad());
    }
    let seconds = match unit {
        "s" => n,
        "m" => n * 60,
        "h" => n * 3_600,
        "d" => n * 86_400,
        _ => return Err(bad()),
    };
    if seconds > 36_500 * 86_400 {
        return Err(bad());
    }
    Ok(Some(chrono::Duration::seconds(seconds)))
}

/// What a sweep at `now` removes: anything made before the cutoff. `None`
/// for something kept forever.
pub fn cutoff(
    now: chrono::DateTime<chrono::Utc>,
    keep: Option<chrono::Duration>,
) -> Option<chrono::DateTime<chrono::Utc>> {
    keep.map(|k| now - k)
}

/// The sealing key: 32 bytes, as 64 hex digits.
pub fn parse_key(hex_key: &str) -> Result<[u8; 32], String> {
    let bytes =
        hex::decode(hex_key.trim()).map_err(|_| "visitors.media_key must be hex".to_string())?;
    bytes
        .try_into()
        .map_err(|_| "visitors.media_key must be 32 bytes (64 hex digits)".to_string())
}

/// What a sealed blob is bound to: the visit and what it is. Sealed with
/// these as associated data, a blob moved to another visit, or a photo
/// passed off as a signature, does not open.
fn binding(visit: uuid::Uuid, kind: &str) -> Vec<u8> {
    format!("css-visit-media-v1\0{visit}\0{kind}").into_bytes()
}

/// Seal `plain` for `visit`'s `kind` (signature, photo): a fresh nonce,
/// then the ciphertext.
pub fn seal(key: &[u8; 32], visit: uuid::Uuid, kind: &str, plain: &[u8]) -> Vec<u8> {
    let cipher = ChaCha20Poly1305::new(key.into());
    let mut nonce = [0u8; 12];
    OsRng.fill_bytes(&mut nonce);
    let aad = binding(visit, kind);
    let sealed = cipher
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: plain,
                aad: &aad,
            },
        )
        .expect("ChaCha20-Poly1305 does not fail to encrypt");
    let mut out = nonce.to_vec();
    out.extend_from_slice(&sealed);
    out
}

/// Open what [`seal`] sealed for this visit and kind; `None` for anything
/// else, including a wrong key.
pub fn open(key: &[u8; 32], visit: uuid::Uuid, kind: &str, sealed: &[u8]) -> Option<Vec<u8>> {
    if sealed.len() < 12 + 16 {
        return None;
    }
    let (nonce, body) = sealed.split_at(12);
    let aad = binding(visit, kind);
    ChaCha20Poly1305::new(key.into())
        .decrypt(
            Nonce::from_slice(nonce),
            Payload {
                msg: body,
                aad: &aad,
            },
        )
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn doc(kind: &str, n: u128) -> Current {
        Current {
            document_id: Uuid::from_u128(n),
            version_id: Uuid::from_u128(100 + n),
            sha256: format!("{n:064x}"),
            kind: kind.to_string(),
            title: format!("Doc {n}"),
        }
    }
    fn says(d: &Current, answer: &str) -> Submitted {
        Submitted {
            version_id: d.version_id,
            sha256: d.sha256.clone(),
            answer: answer.to_string(),
        }
    }

    #[test]
    fn a_full_set_of_answers_is_recorded_in_order() {
        let docs = [doc("required", 1), doc("choice", 2), doc("notice", 3)];
        let got = check_answers(
            &docs,
            &[
                says(&docs[2], "shown"),
                says(&docs[0], "agreed"),
                says(&docs[1], "no"),
            ],
        )
        .unwrap();
        let answers: Vec<_> = got.iter().map(|a| (a.version_id, a.answer)).collect();
        assert_eq!(
            answers,
            vec![
                (docs[0].version_id, "agreed"),
                (docs[1].version_id, "no"),
                (docs[2].version_id, "shown")
            ]
        );
        assert_eq!(got[0].sha256, docs[0].sha256);
        assert_eq!(got[0].document_id, docs[0].document_id);
    }

    #[test]
    fn each_kind_takes_only_its_answers() {
        let req = doc("required", 1);
        for bad in ["yes", "no", "shown", "", "AGREED"] {
            assert!(
                matches!(check_answers(&[req.clone()], &[says(&req, bad)]), Err(VisitError::Invalid(m)) if m.contains("agree")),
                "required took {bad:?}"
            );
        }
        let choice = doc("choice", 2);
        assert!(check_answers(&[choice.clone()], &[says(&choice, "yes")]).is_ok());
        assert!(check_answers(&[choice.clone()], &[says(&choice, "agreed")]).is_err());
        let notice = doc("notice", 3);
        assert!(check_answers(&[notice.clone()], &[says(&notice, "shown")]).is_ok());
        assert!(check_answers(&[notice.clone()], &[says(&notice, "yes")]).is_err());
        let odd = doc("unheard-of", 4);
        assert!(check_answers(&[odd.clone()], &[says(&odd, "agreed")]).is_err());
    }

    #[test]
    fn a_kiosk_out_of_date_is_told_so() {
        let docs = [doc("required", 1), doc("choice", 2)];
        // A document it never showed.
        assert_eq!(
            check_answers(&docs, &[says(&docs[0], "agreed")]),
            Err(VisitError::Stale)
        );
        // The right version, other words.
        let mut changed = says(&docs[1], "yes");
        changed.sha256 = "f".repeat(64);
        assert_eq!(
            check_answers(&docs, &[says(&docs[0], "agreed"), changed]),
            Err(VisitError::Stale)
        );
        // One document unanswered and a stray answer in its place: the counts
        // agree, and it is still out of date.
        let stray = Submitted {
            version_id: Uuid::from_u128(998),
            sha256: "0".repeat(64),
            answer: "agreed".into(),
        };
        assert_eq!(
            check_answers(&docs, &[says(&docs[0], "agreed"), stray]),
            Err(VisitError::Stale)
        );
        // A version no longer served, beside a full set.
        let gone = Submitted {
            version_id: Uuid::from_u128(999),
            sha256: "0".repeat(64),
            answer: "agreed".into(),
        };
        assert_eq!(
            check_answers(
                &docs,
                &[says(&docs[0], "agreed"), says(&docs[1], "yes"), gone]
            ),
            Err(VisitError::Stale)
        );
    }

    #[test]
    fn one_answer_per_document() {
        let d = doc("choice", 1);
        assert!(
            matches!(check_answers(&[d.clone()], &[says(&d, "yes"), says(&d, "no")]), Err(VisitError::Invalid(m)) if m.contains("twice"))
        );
    }

    #[test]
    fn a_recognized_member_is_asked_only_what_is_not_carried() {
        let docs = [doc("required", 1), doc("choice", 2), doc("notice", 3)];
        let earlier = Uuid::from_u128(77);
        let priors = [
            Prior {
                version_id: docs[0].version_id,
                answer: "agreed".into(),
                visit_id: earlier,
            },
            Prior {
                version_id: docs[1].version_id,
                answer: "no".into(),
                visit_id: earlier,
            },
        ];
        // Only the notice is asked now; the two others are carried as they were.
        let got = check_answers_carrying(&docs, &[says(&docs[2], "shown")], &priors).unwrap();
        let summary: Vec<_> = got
            .iter()
            .map(|a| (a.version_id, a.answer, a.carried_from))
            .collect();
        assert_eq!(
            summary,
            vec![
                (docs[0].version_id, "agreed", Some(earlier)),
                (docs[1].version_id, "no", Some(earlier)),
                (docs[2].version_id, "shown", None),
            ]
        );
        // Asked anyway: the answer now is the one kept, not the carried one.
        let again = check_answers_carrying(
            &docs,
            &[says(&docs[1], "yes"), says(&docs[2], "shown")],
            &priors,
        )
        .unwrap();
        assert_eq!((again[1].answer, again[1].carried_from), ("yes", None));
        // Not carried and not answered: out of date.
        assert_eq!(
            check_answers_carrying(&docs, &[], &priors),
            Err(VisitError::Stale)
        );
        // A carried answer that is not an answer at all is not taken.
        let odd = [Prior {
            version_id: docs[2].version_id,
            answer: "maybe".into(),
            visit_id: earlier,
        }];
        assert_eq!(
            check_answers_carrying(&docs[2..], &[], &odd),
            Err(VisitError::Stale)
        );
        // A stray answer beside carried ones is still out of date.
        let stray = Submitted {
            version_id: Uuid::from_u128(555),
            sha256: "0".repeat(64),
            answer: "agreed".into(),
        };
        assert_eq!(
            check_answers_carrying(&docs, &[says(&docs[2], "shown"), stray], &priors),
            Err(VisitError::Stale)
        );
    }

    #[test]
    fn no_documents_no_visits() {
        assert!(matches!(
            check_answers(&[], &[]),
            Err(VisitError::Invalid(_))
        ));
    }

    #[test]
    fn names() {
        assert_eq!(
            check_name("  Ada Lovelace ", "your"),
            Ok("Ada Lovelace".to_string())
        );
        assert!(check_name("  ", "your").is_err());
        assert!(check_name("Ada\nLovelace", "your").is_err());
        assert!(check_name(&"\u{e9}".repeat(MAX_NAME_CHARS), "your").is_ok());
        assert!(check_name(&"a".repeat(MAX_NAME_CHARS + 1), "your").is_err());
    }

    #[test]
    fn minors() {
        assert_eq!(check_minor(Minors::Refuse, false, None, "no"), Ok(None));
        assert_eq!(
            check_minor(Minors::Guardian, false, Some("Grace"), "no"),
            Ok(None)
        );
        assert_eq!(
            check_minor(Minors::Refuse, true, Some("Grace"), "Not today"),
            Err(VisitError::Invalid("Not today".into()))
        );
        assert_eq!(
            check_minor(Minors::Guardian, true, Some(" Grace Hopper "), "no"),
            Ok(Some("Grace Hopper".into()))
        );
        assert!(check_minor(Minors::Guardian, true, None, "no").is_err());
        assert!(check_minor(Minors::Guardian, true, Some(" "), "no").is_err());
        assert_eq!(Minors::parse("guardian"), Some(Minors::Guardian));
        assert_eq!(Minors::parse("refuse"), Some(Minors::Refuse));
        assert_eq!(Minors::parse("Refuse"), None);
    }

    #[test]
    fn signatures_are_pngs_of_a_sane_size() {
        let mut png = PNG_MAGIC.to_vec();
        png.extend_from_slice(&[0; 100]);
        assert!(check_signature(&png).is_ok());
        assert!(check_signature(b"GIF89a....").is_err());
        assert!(check_signature(&png[..7]).is_err());
        png.resize(MAX_SIGNATURE_BYTES, 0);
        assert!(check_signature(&png).is_ok());
        png.push(0);
        assert!(check_signature(&png).is_err());
    }

    #[test]
    fn photos() {
        let jpeg = [0xff, 0xd8, 0xff, 0xe0, 1, 2, 3];
        // A kiosk that takes none: nothing may come.
        assert_eq!(check_photo(false, None, None), Ok(None));
        assert!(check_photo(false, Some("taken"), Some(&jpeg)).is_err());
        assert!(check_photo(false, Some("unavailable"), None).is_err());
        assert!(check_photo(false, None, Some(&jpeg)).is_err());
        // A kiosk that takes them: a status, and a photo exactly when taken.
        assert_eq!(
            check_photo(true, Some("taken"), Some(&jpeg)),
            Ok(Some("taken"))
        );
        assert_eq!(check_photo(true, Some("denied"), None), Ok(Some("denied")));
        assert_eq!(
            check_photo(true, Some("unavailable"), None),
            Ok(Some("unavailable"))
        );
        assert!(check_photo(true, None, None).is_err());
        assert!(check_photo(true, Some("smiled"), None).is_err());
        assert!(check_photo(true, Some("taken"), None).is_err());
        assert!(check_photo(true, Some("denied"), Some(&jpeg)).is_err());
        assert!(check_photo(true, Some("taken"), Some(b"\x89PNG\r\n")).is_err());
        let mut big = jpeg.to_vec();
        big.resize(MAX_PHOTO_BYTES, 0);
        assert!(check_photo(true, Some("taken"), Some(&big)).is_ok());
        big.push(0);
        assert!(check_photo(true, Some("taken"), Some(&big)).is_err());
    }

    #[test]
    fn retention() {
        use chrono::Duration as D;
        assert_eq!(parse_retention(""), Ok(None));
        assert_eq!(parse_retention("  "), Ok(None));
        assert_eq!(parse_retention("365d"), Ok(Some(D::days(365))));
        assert_eq!(parse_retention("12h"), Ok(Some(D::hours(12))));
        assert_eq!(parse_retention("30m"), Ok(Some(D::minutes(30))));
        assert_eq!(parse_retention(" 45s "), Ok(Some(D::seconds(45))));
        assert_eq!(parse_retention("0s"), Ok(Some(D::zero())));
        for bad in [
            "365",
            "d",
            "-1d",
            "1.5d",
            "1y",
            "1 d",
            "36501d",
            "99999999999999d",
        ] {
            assert!(parse_retention(bad).is_err(), "{bad:?} was taken");
        }
        assert!(parse_retention("36500d").is_ok());
        let now = chrono::Utc::now();
        assert_eq!(cutoff(now, None), None);
        assert_eq!(cutoff(now, Some(D::days(1))), Some(now - D::days(1)));
    }

    #[test]
    fn label_values_are_what_was_asked_for() {
        let at = chrono::NaiveDate::from_ymd_opt(2026, 12, 4)
            .unwrap()
            .and_hms_opt(14, 5, 0)
            .unwrap();
        let keys: Vec<String> = ["name", "first_name", "kiosk", "date", "time", "shoe_size"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let v = label_values(&keys, "Ada  Lovelace", "Front door", at);
        assert_eq!(v.get("name").map(String::as_str), Some("Ada  Lovelace"));
        assert_eq!(v.get("first_name").map(String::as_str), Some("Ada"));
        assert_eq!(v.get("kiosk").map(String::as_str), Some("Front door"));
        assert_eq!(v.get("date").map(String::as_str), Some("2026-12-04"));
        assert_eq!(v.get("time").map(String::as_str), Some("2:05 PM"));
        assert!(!v.contains_key("shoe_size"), "a key nobody knows was sent");
        assert_eq!(v.len(), 5);
        // Only what was asked for.
        let only: Vec<String> = vec!["first_name".into()];
        assert_eq!(
            label_values(&only, "Ada", "x", at)
                .into_iter()
                .collect::<Vec<_>>(),
            vec![("first_name".to_string(), "Ada".to_string())]
        );
    }

    #[test]
    fn tokens_and_passes() {
        let a = new_token();
        assert_eq!(a.len(), 43, "{a}");
        assert_ne!(a, new_token(), "two tokens alike");
        assert_eq!(
            token_hash("x"),
            "2d711642b726b04401627ca9fbac32f5c8530fb1903cc4db02258717921a4881"
        );
        assert_eq!(token_hash(&a).len(), 64);
        let code = format!("{PASS_PREFIX}{a}");
        assert_eq!(parse_pass(&code), Some(a.as_str()));
        assert_eq!(parse_pass(&format!(" {code}\n")), Some(a.as_str()));
        assert_eq!(parse_pass(&a), None, "a bare secret is not a pass");
        assert_eq!(parse_pass("csspass:short"), None);
        assert_eq!(
            parse_pass(&format!("{PASS_PREFIX}{}", "!".repeat(43))),
            None
        );
        assert_eq!(parse_pass("https://example.org/anything"), None);
    }

    #[test]
    fn keys() {
        assert_eq!(parse_key(&"ab".repeat(32)), Ok([0xab; 32]));
        assert!(parse_key(&"ab".repeat(31)).is_err());
        assert!(parse_key("zz").is_err());
    }

    #[test]
    fn sealed_media_opens_only_where_it_was_sealed() {
        let key = [7u8; 32];
        let visit = Uuid::from_u128(1);
        let sig = b"\x89PNG\r\n\x1a\nthe signature";
        let sealed = seal(&key, visit, "signature", sig);
        assert!(
            !sealed.windows(sig.len() - 8).any(|w| w == &sig[8..]),
            "the plaintext shows through"
        );
        assert_eq!(
            open(&key, visit, "signature", &sealed).as_deref(),
            Some(&sig[..])
        );
        assert_eq!(
            open(&[8u8; 32], visit, "signature", &sealed),
            None,
            "opened with the wrong key"
        );
        assert_eq!(
            open(&key, Uuid::from_u128(2), "signature", &sealed),
            None,
            "opened for another visit"
        );
        assert_eq!(
            open(&key, visit, "photo", &sealed),
            None,
            "opened as another kind"
        );
        let mut tampered = sealed.clone();
        *tampered.last_mut().unwrap() ^= 1;
        assert_eq!(
            open(&key, visit, "signature", &tampered),
            None,
            "opened after tampering"
        );
        assert_eq!(open(&key, visit, "signature", &sealed[..20]), None);
        // A fresh nonce each time.
        assert_ne!(seal(&key, visit, "signature", sig), sealed);
    }
}
