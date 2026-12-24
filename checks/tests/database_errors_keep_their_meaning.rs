//! A ratchet on handlers that throw away what a database error knew.
//!
//! `ApiError::from(DatabaseError)` classifies: `NotFound` becomes 404, a unique
//! violation becomes 409, a foreign-key violation becomes 409, a not-null or
//! check violation becomes 400, and everything genuinely ours becomes 500.
//! Handlers that write
//!
//! ```ignore
//! state.db.update_tool(id, &payload).map_err(|e| {
//!     tracing::error!("Failed to update tool: {}", e);
//!     ApiError::InternalServerError("Failed to update tool".to_string())
//! })?
//! ```
//!
//! discard all of it. Updating a tool that does not exist answered 500 instead
//! of 404; a colliding name answered 500 instead of 409. The seeded fuzz tier
//! found that one by asking for an id that matches nothing — the first thing
//! anybody would try by hand, and the last thing anybody writes a test for.
//!
//! **This is a ratchet, not a gate.** There are dozens of these and converting
//! them all in one change would be a large diff touching every handler in the
//! API, reviewed by nobody, in exchange for status codes nothing yet asserts.
//! So the count is pinned and may only go down. Fixing one is a normal-sized
//! piece of work; adding one fails here.
//!
//! The same shape as the TypeScript strictness ratchet, and for the same
//! reason: unify the direction, not the date.

use css_checks::repo_root;

/// The current number of sites, per file.
///
/// Written out per file rather than as one total, so that a fix in one handler
/// and a regression in another cannot cancel out — which is the failure mode
/// of every ratchet expressed as a single number.
const BUDGET: &[(&str, usize)] = &[
    // 3 -> 2 with #94. The wiki and site refresh handlers were two copies of
    // the same code, each with its own blanket 500 on the git failure; they are
    // now one `refresh_pages` with one. The copy is gone, so the budget for it
    // goes too.
    ("admin.rs", 2),
    // #87: the alert feed maps every database error through `ApiError::from`
    // and has no 500 of its own.
    ("alerts.rs", 0),
    // 3 -> 4 with the arrival of password reset. The fourth is
    // `PasswordHashUtil::hash` failing while consuming a reset token, which is
    // not a DatabaseError at all -- an Argon2 failure is genuinely the server's
    // problem, and 500 is the honest answer. The same call in
    // `users::change_own_password` is one of the three already counted here.
    // Every database error on the reset path goes through `ApiError::from_db`,
    // which keeps the classification.
    // +1 (#301): registration with no tier in the roles table to give the new
    // account is a deployment fault, not the caller's -- a genuine 500.
    ("auth.rs", 5),
    ("calendar.rs", 0),
    // 0 -> 3 with the #108 masked-read response. The list/issue/disable/release
    // handlers still propagate every DatabaseError with `?`, so a duplicate code
    // is a 409 and a missing card a 404. The three 500s are genuine server
    // faults, none a laundered DatabaseError: the cipher being absent (startup
    // refuses to run without it, so this is an unreachable invariant), a card
    // row with no sealed value to decrypt (a data-integrity fault now that the
    // plaintext column is gone), and the ciphertext failing to open (a wrong key
    // or a corrupted row). Each is the server's own problem and 500 is the
    // honest answer -- the same kind the auth.rs and cmi5.rs entries account for.
    ("cards.rs", 3),
    // 0. Every handler propagates its database error with `?`, so a missing
    // waiver is a 404 and a bad insert keeps its classification -- never a 500.
    ("waivers.rs", 0),
    // All three are genuine server faults, not discarded database
    // classification: a filesystem error extracting a package, a connection-pool
    // failure, and a failure serializing our own launch/statement JSON. The
    // DB-error arm of `From<Cmi5Error>` delegates to `ApiError::from`, so a
    // missing row is still a 404 and a unique violation still a 409.
    ("cmi5.rs", 3),
    ("config.rs", 0),
    // 1, and it is the deliberate kind this check's own message describes.
    // `create_device_invite` generates its own value -- eight emoji -- so when
    // the database cannot store it, the caller supplied nothing and 500 is the
    // honest answer. Every other route answering 500 for unstorable text was
    // answering for text the caller sent, and those are 400s now.
    ("devices.rs", 1),
    ("doors.rs", 0),
    ("errors.rs", 10),
    // 1: `admin_reconcile` answers 500 when the module is enabled but the sync
    // service is absent -- a server inconsistency the caller cannot fix, so 500
    // is the honest code. Every database error in this file goes through
    // `ApiError::from`, keeping a missing row a 404 and a bad request a 400.
    ("groupsio.rs", 1),
    ("home_links.rs", 0),
    ("instance.rs", 0),
    // 1: the `service()` helper's "membership service is not running" -- the
    // module is enabled but was not wired at boot, a server inconsistency the
    // caller cannot fix. Not a laundered DatabaseError (those use
    // `ApiError::from`, which preserves 404/409).
    ("membership.rs", 1),
    // #296: none. Every database error goes through `ApiError::from`, so a
    // signature or step that does not exist is a 404, never a blanket 500.
    ("member_documents.rs", 0),
    ("mfa.rs", 8),
    // #225: none of the four is a database error -- every database error in
    // the file goes through `ApiError::from` (or `OauthError`, which does the
    // same). They are a registered redirect URI that no longer parses, a query
    // string that fails to serialize, and argon2 failing to hash a new secret:
    // each is ours, and 500 is the honest answer.
    ("oidc.rs", 4),
    // #226: none. Every database error goes through `ApiError::from`.
    ("notify.rs", 0),
    ("mod.rs", 0),
    ("pages.rs", 0),
    ("places.rs", 0),
    // 0. Every handler propagates its database error with `?` or through
    // `map_power_conflict` (which delegates to `ApiError::from` for anything but
    // the unique/FK cases it names) -- a missing circuit is a 404, a duplicate
    // receptacle assignment a 409, never a blanket 500.
    ("power.rs", 0),
    // Down from 5: the validation in this file moved to `profile_fields.rs`
    // and the reads now come back from the database rather than the config
    // cache, which retired one blanket 500 along the way.
    ("profiles.rs", 4),
    ("responses.rs", 0),
    // #182: the resource-shaped device path. Its one site re-raises a 500 from
    // the credential primitive unchanged, so a database fault during
    // authentication is not reported as a credential problem -- the same line
    // `authorize_toolguard` carries.
    ("resources.rs", 1),
    ("schedules.rs", 3),
    // 0. Every handler propagates with `?`: a missing tool/device on a binding
    // is a 400 naming the field, an unknown id on a delete is a 404 decided from
    // the row count, and a bad vocabulary value is a 400 rather than a 500 from
    // the column CHECK.
    ("tool_modules.rs", 0),
    // 4: the `service()` helper (as membership.rs) plus three genuine 500s that
    // are not DatabaseErrors -- one-shot dues that are not a positive amount (a
    // config fault, validated at boot) and two upstream Stripe failures wrapping a
    // `StripeError` from checkout/portal. DB errors here use `ApiError::from`.
    ("stripe.rs", 4),
    // 0: the tool-billing API maps DatabaseErrors through `ApiError::from`
    // (preserving 404/409) and has no genuine server-fault 500 of its own.
    ("tool_billing.rs", 0),
    // 0. Every handler propagates its database error with `?`/`ApiError::from`
    // (a missing tier is a 404, a bad insert keeps its classification), never a
    // blanket 500.
    ("tool_tiers.rs", 0),
    // 17 -> 16: #36 collapsed the two separate "check steps"/"check completion"
    // DB calls (each mapped to a 500) in the tool-on gate into one
    // `user_is_authorized_for_tool` call, mapped once.
    // 16 -> 17: #249's module-keys answers 500 for a stored command key that
    // is not text. Not a database error losing its meaning: the key was
    // unsealed fine, and registration only ever stores hex, so it is our own
    // data broken, which is what a 500 is for.
    ("toolguard.rs", 17),
    ("tools.rs", 0),
    ("training.rs", 0),
    // 3, not 2: `change_own_password` (the self-service path, added with the
    // profiles work) hashes the new password, and an Argon2 failure is the
    // server's own fault -- there is nothing the caller can do differently.
    // Same kind as the site already counted in `update_user`. This budget
    // counts every `InternalServerError` in the file, not only the ones
    // converted from a `DatabaseError`, so a legitimate 500 still spends from
    // it; that coarseness is deliberate, since the alternative is a check that
    // can be sidestepped by laundering the error through another type first.
    // #256: three, and none a database error. `[visitors] media_key` failing
    // to parse, when a visit is recorded and when its media is read: it is
    // checked at boot, so this is a key broken by a reload since. And sealed
    // media that will not open with the current key: a key changed with
    // signatures still stored under the old one. Each is ours, and 500 is the
    // honest answer. Every database error goes through `ApiError::from`, so a
    // document, kiosk or visit that is not there is a 404 and a name already
    // taken a 409.
    ("visitors.rs", 3),
    ("users.rs", 3),
    ("webhooks.rs", 0),
    // The RBAC admin API (#65 Phase 3) maps every database failure through
    // `ApiError::from`, so it has no blanket-500 of its own.
    ("rbac_admin.rs", 0),
];

fn counts() -> Vec<(String, usize)> {
    let api = repo_root().join("server/src/api");
    let mut out = Vec::new();
    for entry in std::fs::read_dir(&api).expect("server/src/api must exist") {
        let path = entry.expect("readable").path();
        if path.extension().is_none_or(|e| e != "rs") {
            continue;
        }
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let src = std::fs::read_to_string(&path).unwrap_or_default();
        let n = src
            .lines()
            .filter(|l| {
                let code = l.split("//").next().unwrap_or("");
                code.contains("ApiError::InternalServerError")
            })
            .count();
        out.push((name, n));
    }
    out.sort();
    out
}

#[test]
fn the_scan_found_the_api_module() {
    let counts = counts();
    assert!(
        counts.len() >= 15,
        "found only {} files under server/src/api; the scan is broken",
        counts.len()
    );
    let total: usize = counts.iter().map(|(_, n)| n).sum();
    assert!(
        total >= 50,
        "counted only {total} InternalServerError sites; the scan is broken and \
         the ratchet below would pass over nothing"
    );
}

#[test]
fn no_file_gained_a_blanket_500() {
    let mut regressions = Vec::new();
    let mut improvements = Vec::new();
    let mut unlisted = Vec::new();

    for (file, actual) in counts() {
        match BUDGET.iter().find(|(f, _)| *f == file) {
            Some((_, budget)) => {
                if actual > *budget {
                    regressions.push(format!("{file}: {budget} -> {actual}"));
                } else if actual < *budget {
                    improvements.push(format!("{file}: {budget} -> {actual}"));
                }
            }
            None => unlisted.push(format!("{file}: {actual}")),
        }
    }

    assert!(
        regressions.is_empty(),
        "these files gained `ApiError::InternalServerError` sites:\n{}\n\n\
         A handler that maps a DatabaseError to a bare 500 discards what the \
         error knew: a missing row becomes 500 instead of 404, a collision \
         becomes 500 instead of 409, and the caller is told the server broke \
         about something they can fix. Log it and return `ApiError::from(e)`.\n\n\
         If the error genuinely is ours -- a serialization failure, a config \
         problem -- 500 is right, and the budget in this file goes up with the \
         reason in the commit message.",
        regressions.join("\n")
    );

    assert!(
        unlisted.is_empty(),
        "new files under server/src/api are not in the ratchet's \
         budget:\n{}\n\nAdd them with their current count.",
        unlisted.join("\n")
    );

    // The ratchet has to tighten when somebody does the work, or it stops
    // meaning anything within a month.
    assert!(
        improvements.is_empty(),
        "these files now have FEWER blanket 500s than the budget allows -- good \
         news, and the budget has to come down to match or the ground that was \
         won is given back:\n{}\n\n\
         Update BUDGET in this file.",
        improvements.join("\n")
    );
}

#[test]
fn the_one_the_fuzz_tier_found_is_actually_fixed() {
    // A ratchet says "no worse". This says the specific defect is gone, which a
    // count cannot: the number would be identical if somebody deleted a
    // different InternalServerError and reinstated this one.
    let src = std::fs::read_to_string(repo_root().join("server/src/api/tools.rs"))
        .expect("server/src/api/tools.rs must exist");
    let at = src
        .find("async fn update_tool(")
        .expect("update_tool must still exist");
    let body = &src[at..];
    let end = body.find("\n}\n").unwrap_or(body.len());
    let body = &body[..end];

    assert!(
        body.contains("ApiError::from(e)"),
        "update_tool no longer converts the database error. Updating a tool that \
         does not exist answers 500 again, rather than 404."
    );
    assert!(
        !body.contains("ApiError::InternalServerError"),
        "update_tool is back to a blanket 500"
    );
}
