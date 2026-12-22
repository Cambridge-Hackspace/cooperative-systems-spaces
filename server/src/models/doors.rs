use chrono::{DateTime, Utc};
use diesel::prelude::*;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::schema::{access_rules, door_access_events, door_checkins, doors};

// ---------------------------------------------------------------------------
// doors
// ---------------------------------------------------------------------------

/// A door. #101: the device that drives its strike is a `device_bindings` row
/// with role `edge`, not a column here -- resolve it with
/// `DatabaseManager::door_edge_device`. It was the last ad-hoc device
/// association left once tools bound through a binding row.
#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize)]
#[diesel(table_name = doors)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Door {
    pub id: Uuid,
    pub name: String,
    pub location: Option<String>,
    pub description: Option<String>,
    pub enabled: bool,
    pub created_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub place_id_from: Option<Uuid>,
    pub place_id_to: Option<Uuid>,
}

#[derive(Debug, Clone, Insertable)]
#[diesel(table_name = doors)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct NewDoor {
    pub name: String,
    pub location: Option<String>,
    pub description: Option<String>,
    pub enabled: bool,
    pub created_by: Option<Uuid>,
    /// Required on insert; every new door must connect two places (use a
    /// special place like `Outside` for exterior doors).
    pub place_id_from: Uuid,
    pub place_id_to: Uuid,
}

#[derive(Debug, Clone, AsChangeset)]
#[diesel(table_name = doors)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct UpdateDoor {
    pub name: Option<String>,
    pub location: Option<Option<String>>,
    pub description: Option<Option<String>>,
    pub enabled: Option<bool>,
    pub updated_at: Option<DateTime<Utc>>,
    /// PATCH-style: `Some(uuid)` = set; `None` = leave alone. Setting to
    /// NULL is intentionally not exposed — every door must connect two
    /// places (use a special place like `Outside` for exterior doors).
    pub place_id_from: Option<Uuid>,
    pub place_id_to: Option<Uuid>,
}

// ---------------------------------------------------------------------------
// access_rules (was door_access_rules, #101)
// ---------------------------------------------------------------------------

/// One of the legal values of `access_rules.kind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DoorRuleKind {
    /// "This role's level or higher" (the tier hierarchy).
    Role,
    /// "Holds this role", directly or through a role that inherits it (#271).
    /// Levels say nothing here: a member given "wood shop" matches a has_role
    /// "wood shop" rule, and an admin who was never given it does not.
    #[serde(rename = "has_role")]
    HasRole,
    User,
    Card,
    /// Holds the door's strike unlocked (no card required) whenever the rule's
    /// schedule is active — the "public access hours" / off-period latch. The
    /// container `rename_all = "lowercase"` would emit `openaccess`; pin the
    /// wire/DB token to `open_access` so serde agrees with `as_str`, the CHECK
    /// constraint, and the frontend.
    #[serde(rename = "open_access")]
    OpenAccess,
}

impl DoorRuleKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Role => "role",
            Self::HasRole => "has_role",
            Self::User => "user",
            Self::Card => "card",
            Self::OpenAccess => "open_access",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "role" => Some(Self::Role),
            "has_role" => Some(Self::HasRole),
            "user" => Some(Self::User),
            "card" => Some(Self::Card),
            "open_access" => Some(Self::OpenAccess),
            _ => None,
        }
    }
}

/// One of the legal values of `access_rules.effect`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DoorRuleEffect {
    Allow,
    Deny,
}

impl DoorRuleEffect {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Deny => "deny",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "allow" => Some(Self::Allow),
            "deny" => Some(Self::Deny),
            _ => None,
        }
    }
}

/// A rule attached to a resource (a door or a tool), #101. Was `DoorAccessRule`;
/// now keyed on `resource_id` since a door and a tool are both resources.
#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize)]
#[diesel(table_name = access_rules)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct AccessRule {
    pub id: Uuid,
    pub resource_id: Uuid,
    pub kind: String,
    pub value: String,
    pub effect: String,
    pub created_at: DateTime<Utc>,
    /// Optional time-of-week schedule that gates this rule. `None` = always.
    pub schedule_id: Option<Uuid>,
}

#[derive(Debug, Clone, Insertable)]
#[diesel(table_name = access_rules)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct NewAccessRule {
    pub resource_id: Uuid,
    pub kind: String,
    pub value: String,
    pub effect: String,
    pub schedule_id: Option<Uuid>,
}

// ---------------------------------------------------------------------------
// door_access_events
// ---------------------------------------------------------------------------

/// Source / nature of an unlock attempt. Stored as text so we can grow the
/// vocabulary without a migration; the CHECK constraint on the column keeps
/// us honest about which values are legal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DoorAccessMethod {
    Rfid,
    QrCheckin,
    AdminRemote,
}

impl DoorAccessMethod {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Rfid => "rfid",
            Self::QrCheckin => "qr_checkin",
            Self::AdminRemote => "admin_remote",
        }
    }
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize)]
#[diesel(table_name = door_access_events)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct DoorAccessEvent {
    pub id: Uuid,
    pub door_id: Uuid,
    pub user_id: Option<Uuid>,
    pub method: String,
    pub card_id_attempted: Option<String>,
    pub granted: bool,
    pub reason: Option<String>,
    pub ip_address: Option<String>,
    pub occurred_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Insertable)]
#[diesel(table_name = door_access_events)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct NewDoorAccessEvent {
    pub door_id: Uuid,
    pub user_id: Option<Uuid>,
    pub method: String,
    pub card_id_attempted: Option<String>,
    pub granted: bool,
    pub reason: Option<String>,
    pub ip_address: Option<String>,
    pub occurred_at: DateTime<Utc>,
}

// ---------------------------------------------------------------------------
// door_checkins
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize)]
#[diesel(table_name = door_checkins)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct DoorCheckin {
    pub id: Uuid,
    pub door_id: Uuid,
    pub user_id: Uuid,
    pub door_access_event_id: Option<Uuid>,
    pub ip_address: Option<String>,
    pub user_agent: Option<String>,
    pub occurred_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Insertable)]
#[diesel(table_name = door_checkins)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct NewDoorCheckin {
    pub door_id: Uuid,
    pub user_id: Uuid,
    pub door_access_event_id: Option<Uuid>,
    pub ip_address: Option<String>,
    pub user_agent: Option<String>,
}
