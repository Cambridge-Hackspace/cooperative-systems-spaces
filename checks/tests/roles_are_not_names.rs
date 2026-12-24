//! The server decides nothing by a role's name (#301).
//!
//! Which roles are tiers, how they rank and what they mean are data: the
//! `roles.is_tier` flag, `roles.level`, and the permissions a tier carries
//! (`member.access`, `staff.access`, `admin.access`). Until #301 the five
//! seeded names were spelled out in code -- a `TIERS` list, a ceiling "at
//! `active`", a door's staff rule, the signup default -- so renaming a tier or
//! adding one (an onboarding tier below active, #297) needed a code change,
//! and one lookup had already rotted: home-link audiences asked for a role
//! called "member" for months after it was renamed `active`, so a "Member"
//! link was shown to nobody.
//!
//! This scans the server's production code (each file up to its first
//! `#[cfg(test)]`) for the two shapes that took: a reference to the seed-name
//! constants, and a role lookup handed a string literal.
//!
//! One narrowing, for exactly what it covers: `config.rs` may name the seed
//! constants as the *defaults* of `membership.member_role` / `lapsed_role`. A
//! default is seed data -- what an unconfigured deployment starts with -- and
//! the value in force is checked against the roles table at boot and reload.
//!
//! What this does not prove: that no name-based decision exists in a shape not
//! listed here. The unit tests (rbac, membership_plans, home_links) carry the
//! behavioural claim, against graphs whose tiers are renamed.

use std::path::{Path, PathBuf};

use css_checks::repo_root;

/// Role lookups that take a name. Handed a literal, each is a decision by name.
const LOOKUPS: &[&str] = &[
    "level_of_name(\"",
    "role_id(\"",
    "has_permission_for_role_name(\"",
    "set_user_primary_role(",
    "holds_role(",
];

const SEED_NAMES: &[&str] = &[
    "guest",
    "historical",
    "active",
    "staff",
    "admin",
    "member",
    "newbie",
];

/// The `config.rs` default lines the narrowing above allows, verbatim.
const ALLOWED_DEFAULTS: &[&str] = &[
    "member_role: crate::models::role::ACTIVE.to_string(),",
    "lapsed_role: crate::models::role::HISTORICAL.to_string(),",
];

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            rust_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// The production part of a source file: everything before its first
/// `#[cfg(test)]` line.
fn production(text: &str) -> &str {
    match text.find("\n#[cfg(test)]") {
        Some(i) => &text[..i],
        None => text,
    }
}

/// Every offending line in `text`, as `line: reason: source`. `file` is the
/// path relative to `server/src`, for the narrowing.
fn offences(file: &str, text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (i, line) in production(text).lines().enumerate() {
        let t = line.trim();
        if t.starts_with("//") {
            continue;
        }
        if file != "models.rs" && t.contains("models::role::") {
            let allowed = file == "config.rs" && ALLOWED_DEFAULTS.contains(&t);
            if !allowed {
                out.push(format!("{}: a seed-name constant: {t}", i + 1));
            }
        }
        for lookup in LOOKUPS {
            let Some(at) = t.find(lookup) else { continue };
            let args = &t[at + lookup.len()..];
            let literal = lookup.ends_with('"')
                || SEED_NAMES
                    .iter()
                    .any(|n| args.contains(&format!("\"{n}\"")));
            if literal {
                out.push(format!(
                    "{}: a role looked up by a literal name: {t}",
                    i + 1
                ));
            }
        }
    }
    out
}

#[test]
fn production_code_makes_no_decision_by_a_role_name() {
    let src = repo_root().join("server/src");
    let mut files = Vec::new();
    rust_files(&src, &mut files);
    files.sort();
    assert!(
        files.len() > 50,
        "the corpus is the server's sources: found {}",
        files.len()
    );
    let mut found = Vec::new();
    for f in &files {
        let rel = f.strip_prefix(&src).unwrap().to_string_lossy().to_string();
        let text = std::fs::read_to_string(f).unwrap();
        for o in offences(&rel, &text) {
            found.push(format!("server/src/{rel}:{o}"));
        }
    }
    assert!(
        found.is_empty(),
        "role names deciding things:\n{}",
        found.join("\n")
    );
}

// Self-test: each shape fires on the code #301 removed, verbatim, and stays
// quiet on what must stay legal.
#[cfg(test)]
mod the_check_rejects_what_it_is_for {
    use super::*;

    #[test]
    fn the_rotted_home_link_lookup_fires() {
        let src = r#"    let member_level = graph.level_of_name("member").unwrap_or(i16::MAX);"#;
        assert_eq!(offences("api/home_links.rs", src).len(), 1);
    }

    #[test]
    fn a_seed_constant_fires() {
        let src = "            .level_of_name(crate::models::role::ACTIVE)";
        assert_eq!(offences("database.rs", src).len(), 1);
        let src = "        crate::models::role::GUEST";
        assert_eq!(offences("api/auth.rs", src).len(), 1);
    }

    #[test]
    fn a_literal_primary_role_fires() {
        let src = r#"        self.db.set_user_primary_role(uid, "active")?;"#;
        assert_eq!(offences("membership.rs", src).len(), 1);
    }

    #[test]
    fn the_config_defaults_are_allowed_only_in_config() {
        let src = "            member_role: crate::models::role::ACTIVE.to_string(),";
        assert!(offences("config.rs", src).is_empty());
        assert_eq!(offences("membership.rs", src).len(), 1);
    }

    #[test]
    fn lookups_by_a_variable_and_test_code_stay_legal() {
        let src = "        let level = graph.level_of_name(&member_role).unwrap_or(0);\n\
                   #[cfg(test)]\n\
                   mod tests { fn t() { g.level_of_name(\"active\"); } }";
        assert!(offences("membership.rs", src).is_empty());
    }
}
