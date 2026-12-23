use chrono::{DateTime, Utc};
use diesel::prelude::*;
use serde::Serialize;
use uuid::Uuid;

use crate::schema::{
    member_signatures, training_step_documents, visitor_document_versions, visitor_documents,
};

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
    /// Who reads it (#296): [`AUDIENCE_VISITORS`], [`AUDIENCE_MEMBERS`] or
    /// [`AUDIENCE_BOTH`]. The kiosk shows only those visitors read.
    pub audience: String,
    /// For members: whether a new version must be signed again by everyone
    /// (`true`), or only by those who have not signed it yet.
    pub members_sign_again: bool,
}

pub const AUDIENCE_VISITORS: &str = "visitors";
pub const AUDIENCE_MEMBERS: &str = "members";
pub const AUDIENCE_BOTH: &str = "both";

/// Whether an audience value is one the database accepts.
pub fn is_audience(s: &str) -> bool {
    matches!(s, AUDIENCE_VISITORS | AUDIENCE_MEMBERS | AUDIENCE_BOTH)
}

#[derive(Debug, Clone, Insertable)]
#[diesel(table_name = visitor_documents)]
pub struct NewVisitorDocument {
    pub slug: String,
    pub position: i32,
    pub agreement_days: Option<i32>,
    pub created_by: Option<Uuid>,
    pub audience: String,
    pub members_sign_again: bool,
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
    pub audience: Option<String>,
    pub members_sign_again: Option<bool>,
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

/// A document on a signing step (#296), in the step's order.
#[derive(Debug, Clone, Serialize, Queryable, Selectable, Insertable)]
#[diesel(table_name = training_step_documents)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct TrainingStepDocument {
    pub training_step_id: Uuid,
    pub document_id: Uuid,
    pub position: i32,
}

/// One signature to one version of a document (#296). Never changed or
/// removed: the database refuses both, but for `user_id` (a merge).
#[derive(Debug, Clone, Queryable, Selectable)]
#[diesel(table_name = member_signatures)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct MemberSignature {
    pub id: Uuid,
    pub user_id: Uuid,
    pub training_step_id: Option<Uuid>,
    pub document_id: Uuid,
    pub version_id: Uuid,
    pub sha256: String,
    pub method: String,
    pub typed_name: Option<String>,
    pub drawing_png: Option<Vec<u8>>,
    pub ip: Option<String>,
    pub user_agent: Option<String>,
    pub signed_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Insertable)]
#[diesel(table_name = member_signatures)]
pub struct NewMemberSignature {
    pub user_id: Uuid,
    pub training_step_id: Option<Uuid>,
    pub document_id: Uuid,
    pub version_id: Uuid,
    pub sha256: String,
    pub method: String,
    pub typed_name: Option<String>,
    pub drawing_png: Option<Vec<u8>>,
    pub ip: Option<String>,
    pub user_agent: Option<String>,
}
