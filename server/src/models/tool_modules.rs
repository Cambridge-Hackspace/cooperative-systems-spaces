//! Tool module bindings + safety interlocks (#83, data foundation).
//!
//! Vocabularies (role, on_disconnect, interlock kind/condition/reset/enforcement)
//! are TEXT columns guarded by CHECK constraints in the migration; these consts are
//! the Rust-side source of truth. `checks/tests/text_check_vocabularies_match.rs` asserts
//! the two agree, so a value can't be added on one side and forgotten on the other.

use crate::schema::{device_bindings, tool_interlocks};
use chrono::{DateTime, Utc};
use diesel::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

/// The role a device fills for the resource it is bound to (#101).
///
/// `reader` / `power` / `sensor` are a tool's access chain; `edge` is the local
/// coordinator that drives a door's strike, which used to be the ad-hoc
/// `doors.edge_device_id` column. `strike` (#182) is the latch itself expressed
/// as a binding: the device that releases a door for a moment on a yes, with
/// the pulse length and the open-access hold as its profile -- what
/// `doors.unlock_duration_ms` used to be, now on the device that does it, so a
/// door, a tool and a room are the same resource with different bindings.
/// Every value here must also be a declarable `device_role` (a device cannot be
/// bound in a role it does not claim) -- `checks/tests/device_capabilities_agree.rs`
/// asserts that containment, and `text_check_vocabularies_match.rs` asserts this
/// set equals the SQL CHECK.
///
/// Was `module_role`, renamed when `edge` joined: a coordinator is not a module.
pub mod binding_role {
    pub const READER: &str = "reader";
    pub const POWER: &str = "power";
    pub const SENSOR: &str = "sensor";
    pub const EDGE: &str = "edge";
    pub const STRIKE: &str = "strike";
    /// #256: the display of a visitor kiosk.
    pub const KIOSK: &str = "kiosk";
    pub const ALL: [&str; 6] = [READER, POWER, SENSOR, EDGE, STRIKE, KIOSK];
}

/// Fail-safe behaviour when a module loses its link (#83 sec 6).
pub mod on_disconnect {
    pub const FAIL_OFF: &str = "fail_off";
    pub const HOLD_LAST: &str = "hold_last";
    pub const IGNORE: &str = "ignore";
    pub const ALL: [&str; 3] = [FAIL_OFF, HOLD_LAST, IGNORE];
}

/// Interlock kind: an AND-ed start precondition or an OR-ed trip.
pub mod interlock_kind {
    pub const START_GATE: &str = "start_gate";
    pub const TRIP: &str = "trip";
    pub const ALL: [&str; 2] = [START_GATE, TRIP];
}

/// The enumerated condition vocabulary an interlock can reference.
pub mod interlock_condition {
    pub const DOOR_OPEN: &str = "door_open";
    pub const ESTOP: &str = "estop";
    pub const LID_OPEN: &str = "lid_open";
    pub const FLOW_OK: &str = "flow_ok";
    pub const AUTHORIZED: &str = "authorized";
    pub const AUTH_EXPIRED: &str = "auth_expired";
    pub const DRAW_OVER: &str = "draw_over";
    pub const MODULE_OFFLINE: &str = "module_offline";
    pub const ALL: [&str; 8] = [
        DOOR_OPEN,
        ESTOP,
        LID_OPEN,
        FLOW_OK,
        AUTHORIZED,
        AUTH_EXPIRED,
        DRAW_OVER,
        MODULE_OFFLINE,
    ];
}

/// How a latched trip re-arms.
pub mod interlock_reset {
    pub const RE_AUTH: &str = "re_auth";
    pub const OPERATOR_ACK: &str = "operator_ack";
    pub const AUTO: &str = "auto";
    pub const ALL: [&str; 3] = [RE_AUTH, OPERATOR_ACK, AUTO];
}

/// Where an interlock is enforced (#83 sec 5).
pub mod enforcement {
    pub const FIRMWARE: &str = "firmware";
    pub const EDGE: &str = "edge";
    pub const SERVER: &str = "server";
    pub const ALL: [&str; 3] = [FIRMWARE, EDGE, SERVER];
}

/// A binding of one `space_device` to a resource (a tool or a door) in a role
/// (#101). Was `ToolModule`; keyed on `resource_id` now that a door and a tool are
/// both resources bound the same way.
#[derive(Debug, Clone, Queryable, Selectable, Serialize, Deserialize)]
#[diesel(table_name = device_bindings)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct DeviceBinding {
    pub id: Uuid,
    pub resource_id: Uuid,
    pub device_id: Uuid,
    pub role: String,
    pub name: String,
    pub params: Value,
    pub on_disconnect: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// Start sequencing for a `power` binding (#179): bindings in a lower stage
    /// must confirm they are energized before this one is leased.
    pub start_stage: i32,
    /// Spin-up: wait this long after the stage before it confirms.
    pub start_delay_ms: i32,
    /// Keep this binding leased this long after any denial.
    pub run_on_ms: i32,
    /// `strike` only (#182): how long the latch is released on a yes, in ms.
    /// Zero on every other role. Appended last: positional Queryable.
    pub pulse_ms: i32,
    /// `strike` only (#182): whether this latch is held released for the whole
    /// of an open-access window, or only pulsed on each badge. A latch that
    /// cannot be held energized says `false`, and the door's `hold_unlock_until`
    /// is then never set.
    pub hold_open_access: bool,
}

/// A new device binding for insertion.
#[derive(Debug, Clone, Insertable, Serialize, Deserialize)]
#[diesel(table_name = device_bindings)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct NewDeviceBinding {
    pub resource_id: Uuid,
    pub device_id: Uuid,
    pub role: String,
    pub name: String,
    pub params: Value,
    pub on_disconnect: String,
    pub start_stage: i32,
    pub start_delay_ms: i32,
    pub run_on_ms: i32,
    pub pulse_ms: i32,
    pub hold_open_access: bool,
}

/// A configurable safety interlock rule for a tool.
#[derive(Debug, Clone, Queryable, Selectable, Serialize, Deserialize)]
#[diesel(table_name = tool_interlocks)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct ToolInterlock {
    pub id: Uuid,
    pub tool_id: Uuid,
    pub kind: String,
    pub condition: String,
    pub source_module_id: Option<Uuid>,
    pub debounce_ms: i32,
    pub latch: bool,
    pub reset: String,
    pub enforcement: String,
    pub enabled: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// A new interlock rule for insertion.
#[derive(Debug, Clone, Insertable, Serialize, Deserialize)]
#[diesel(table_name = tool_interlocks)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct NewToolInterlock {
    pub tool_id: Uuid,
    pub kind: String,
    pub condition: String,
    pub source_module_id: Option<Uuid>,
    pub debounce_ms: i32,
    pub latch: bool,
    pub reset: String,
    pub enforcement: String,
    pub enabled: bool,
}
