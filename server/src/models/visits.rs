use chrono::{DateTime, Utc};
use diesel::prelude::*;
use serde::Serialize;
use uuid::Uuid;

use crate::schema::{kiosk_taps, visit_agreements, visit_media, visitor_kiosks, visits};

/// A visitor kiosk (#256): a resource of kind `kiosk`, sharing its id with
/// its `resources` row. Its display is a device bound to it in the `kiosk`
/// role.
#[derive(Debug, Clone, Serialize, Queryable, Selectable, Identifiable)]
#[diesel(table_name = visitor_kiosks)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct VisitorKiosk {
    pub id: Uuid,
    pub name: String,
    pub place_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// Takes a security photo when a visitor signs in (part 3).
    pub take_photo: bool,
    /// Asks the member being visited to tap their card (part 4a): off,
    /// optional or required.
    pub host_tap: String,
}

#[derive(Debug, Clone, Insertable)]
#[diesel(table_name = visitor_kiosks)]
pub struct NewVisitorKiosk {
    pub id: Uuid,
    pub name: String,
    pub place_id: Option<Uuid>,
}

#[derive(Debug, Clone, Default, AsChangeset)]
#[diesel(table_name = visitor_kiosks)]
pub struct UpdateVisitorKiosk {
    pub name: Option<String>,
    pub place_id: Option<Option<Uuid>>,
    pub take_photo: Option<bool>,
    pub host_tap: Option<String>,
    pub updated_at: Option<DateTime<Utc>>,
}

/// One visit: who signed in at which kiosk, and when. What they agreed to is
/// in `visit_agreements`; what they drew, sealed, in `visit_media`.
#[derive(Debug, Clone, Serialize, Queryable, Selectable, Identifiable)]
#[diesel(table_name = visits)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Visit {
    pub id: Uuid,
    pub kiosk_id: Uuid,
    pub place_id: Option<Uuid>,
    pub visitor_name: String,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub minor: bool,
    pub guardian_name: Option<String>,
    pub client_time: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    /// How the security photo went; `None` at a kiosk that takes none.
    pub photo_status: Option<String>,
    /// Held against retention (part 5): when, by whom, and why.
    pub held_at: Option<DateTime<Utc>>,
    pub held_by: Option<Uuid>,
    pub hold_reason: Option<String>,
    /// When the sweep last removed this visit's signature or photo.
    pub media_removed_at: Option<DateTime<Utc>>,
    /// The member whose card was tapped, for a recognized visit (part 4a).
    pub user_id: Option<Uuid>,
    /// The member visited, when the kiosk asked them to tap.
    pub host_user_id: Option<Uuid>,
}

#[derive(Debug, Clone, Insertable)]
#[diesel(table_name = visits)]
pub struct NewVisit {
    pub id: Uuid,
    pub kiosk_id: Uuid,
    pub place_id: Option<Uuid>,
    pub visitor_name: String,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub minor: bool,
    pub guardian_name: Option<String>,
    pub client_time: Option<DateTime<Utc>>,
    pub photo_status: Option<String>,
    pub user_id: Option<Uuid>,
    pub host_user_id: Option<Uuid>,
}

#[derive(Debug, Clone, Insertable)]
#[diesel(table_name = visit_agreements)]
pub struct NewVisitAgreement {
    pub visit_id: Uuid,
    pub document_id: Uuid,
    pub version_id: Uuid,
    pub sha256: String,
    pub answer: String,
    /// The earlier visit an agreement was carried from (part 4a).
    pub carried_from: Option<Uuid>,
}

#[derive(Debug, Clone, Insertable)]
#[diesel(table_name = visit_media)]
pub struct NewVisitMedia {
    pub visit_id: Uuid,
    pub kind: String,
    pub sealed: Vec<u8>,
}

/// A card tapped at a kiosk's reader (part 4a), waiting for its display.
#[derive(Debug, Clone, Serialize, Queryable, Selectable, Identifiable)]
#[diesel(table_name = kiosk_taps)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct KioskTap {
    pub id: Uuid,
    pub kiosk_id: Uuid,
    /// `None`: a card nobody holds.
    pub user_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub taken_at: Option<DateTime<Utc>>,
}
