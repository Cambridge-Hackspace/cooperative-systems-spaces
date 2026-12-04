//! The trigger that keeps visitor document versions immutable (#256) must
//! guard every column of the table but `created_by`.
//!
//! A version is evidence of what a visitor was shown and asked. The
//! application never edits one, and the trigger in
//! `2026-12-04-100000-0000_visitor_documents` makes the database refuse an
//! edit too -- except to `created_by`, which merging two accounts and deleting
//! one both rewrite. The trigger names the guarded columns one by one, so a
//! column added to the table later is unguarded until somebody adds it to the
//! trigger as well. Nothing would say so: the stack tier never writes SQL, so
//! it cannot try an edit and watch it fail.
//!
//! So this compares two independent statements of the columns: `schema.rs`,
//! which `schema_lists_every_table` keeps honest about the tables, and the
//! trigger's `NEW.<column> IS DISTINCT FROM OLD.<column>` clauses, read from
//! the last migration that defines the trigger function.
//!
//! What this does not prove: that the trigger runs, or refuses. The stack
//! tier's `visitors` stage reads from the catalog that it is attached, before
//! UPDATE and DELETE; its refusal is exercised by nothing.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

const TABLE: &str = "visitor_document_versions";
const FUNCTION: &str = "visitor_document_versions_are_immutable";
/// The one column the trigger lets change, and why: who wrote a version is
/// not what it says, and user_merge.rs and ON DELETE SET NULL rewrite it.
const MAY_CHANGE: &[&str] = &["created_by"];

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}

/// The columns `schema.rs` lists for `table`.
fn schema_columns(schema: &str, table: &str) -> BTreeSet<String> {
    let start = schema
        .find(&format!("    {table} (id) {{"))
        .unwrap_or_else(|| panic!("schema.rs has no table {table}"));
    let block = &schema[start..];
    let end = block.find("\n    }").expect("an unclosed table block");
    block[..end]
        .lines()
        .skip(1)
        .filter_map(|l| {
            l.trim()
                .split_once(" -> ")
                .map(|(c, _)| c.trim().to_string())
        })
        .collect()
}

/// The columns a trigger function's body compares, `NEW.c IS DISTINCT FROM
/// OLD.c`, each with both sides naming the same column.
fn guarded_columns(sql: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for clause in sql.split("NEW.").skip(1) {
        let Some((col, rest)) = clause.split_once(" IS DISTINCT FROM OLD.") else {
            continue;
        };
        let other: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        assert_eq!(col, other, "a clause compares NEW.{col} with OLD.{other}");
        out.insert(col.to_string());
    }
    out
}

/// The text of the last migration that defines the function.
fn last_definition() -> (String, String) {
    let mut dirs: Vec<PathBuf> = fs::read_dir(repo().join("server/migrations"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    dirs.iter()
        .rev()
        .find_map(|d| {
            let sql = fs::read_to_string(d.join("up.sql")).ok()?;
            sql.contains(&format!("FUNCTION {FUNCTION}()"))
                .then(|| (d.file_name().unwrap().to_string_lossy().into_owned(), sql))
        })
        .unwrap_or_else(|| panic!("no migration defines {FUNCTION}"))
}

fn unguarded(schema: &str, sql: &str) -> (BTreeSet<String>, BTreeSet<String>) {
    let columns = schema_columns(schema, TABLE);
    let guarded = guarded_columns(sql);
    let should: BTreeSet<String> = columns
        .iter()
        .filter(|c| !MAY_CHANGE.contains(&c.as_str()))
        .cloned()
        .collect();
    let missing = should.difference(&guarded).cloned().collect();
    let extra = guarded.difference(&should).cloned().collect();
    (missing, extra)
}

#[test]
fn every_column_but_created_by_is_guarded() {
    let schema = fs::read_to_string(repo().join("server/src/schema.rs")).unwrap();
    let (migration, sql) = last_definition();
    let columns = schema_columns(&schema, TABLE);
    assert!(
        columns.len() >= 10,
        "found only {columns:?}; the scan is broken"
    );
    let (missing, extra) = unguarded(&schema, &sql);
    assert!(
        missing.is_empty(),
        "{migration}'s {FUNCTION} lets these columns of {TABLE} change: {missing:?}"
    );
    assert!(
        extra.is_empty(),
        "{migration}'s {FUNCTION} guards columns {TABLE} does not have, or ones it should let change: {extra:?}"
    );
}

// The check, fed what a trigger that forgot a column would look like.
#[test]
fn the_check_finds_a_forgotten_column() {
    let schema = fs::read_to_string(repo().join("server/src/schema.rs")).unwrap();
    let (_, sql) = last_definition();
    let forgot = sql.replace(
        "        OR NEW.body_html IS DISTINCT FROM OLD.body_html\n",
        "",
    );
    assert_ne!(
        forgot, sql,
        "the fixture no longer matches the migration's layout"
    );
    let (missing, _) = unguarded(&schema, &forgot);
    assert_eq!(
        missing.into_iter().collect::<Vec<_>>(),
        vec!["body_html".to_string()]
    );

    // And one that guarded created_by after all, which would refuse a merge.
    let both = sql.replace(
        "        OR NEW.created_at IS DISTINCT FROM OLD.created_at\n",
        "        OR NEW.created_at IS DISTINCT FROM OLD.created_at\n        OR NEW.created_by IS DISTINCT FROM OLD.created_by\n",
    );
    assert_ne!(
        both, sql,
        "the fixture no longer matches the migration's layout"
    );
    let (_, extra) = unguarded(&schema, &both);
    assert_eq!(
        extra.into_iter().collect::<Vec<_>>(),
        vec!["created_by".to_string()]
    );
}
