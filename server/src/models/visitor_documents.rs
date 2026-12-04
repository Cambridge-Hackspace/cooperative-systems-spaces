use chrono::{DateTime, Utc};
use diesel::prelude::*;
use serde::Serialize;
use uuid::Uuid;

use crate::schema::{visitor_document_versions, visitor_documents};

/// A document visitors read at the visitor kiosk (#256): its name, place in
/// the order, and how long an agreement to it lasts. What it says is in its
/// versions.
#[derive(Debug, Clone, Serialize, Queryable, Selectable, Identifiable)]
#[diesel(table_name = visitor_documents)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct VisitorDocument {
    pub id: Uuid,
    pub slug: String,
    pub position: i32,
    pub agreement_days: Option<i32>,
    pub retired_at: Option<DateTime<Utc>>,
    pub created_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Insertable)]
#[diesel(table_name = visitor_documents)]
pub struct NewVisitorDocument {
    pub slug: String,
    pub position: i32,
    pub agreement_days: Option<i32>,
    pub created_by: Option<Uuid>,
}

/// A change to a document's place, agreement period or retirement. `None`
/// leaves a field as it is; `Some(None)` clears a nullable one.
#[derive(Debug, Clone, Default, AsChangeset)]
#[diesel(table_name = visitor_documents)]
pub struct UpdateVisitorDocument {
    pub position: Option<i32>,
    pub agreement_days: Option<Option<i32>>,
    pub retired_at: Option<Option<DateTime<Utc>>>,
    pub updated_at: Option<DateTime<Utc>>,
}

/// One immutable version of a document: everything a visitor is shown and
/// asked. Rows are never updated or deleted, by the application or (through
/// a trigger) the database.
#[derive(Debug, Clone, Serialize, Queryable, Selectable, Identifiable)]
#[diesel(table_name = visitor_document_versions)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct VisitorDocumentVersion {
    pub id: Uuid,
    pub document_id: Uuid,
    pub version: i64,
    pub title: String,
    pub kind: String,
    pub body_markdown: String,
    pub body_html: String,
    pub sha256: String,
    pub created_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Insertable)]
#[diesel(table_name = visitor_document_versions)]
pub struct NewVisitorDocumentVersion {
    pub document_id: Uuid,
    pub version: i64,
    pub title: String,
    pub kind: String,
    pub body_markdown: String,
    pub body_html: String,
    pub sha256: String,
    pub created_by: Option<Uuid>,
}
