//! Data models for the membership dues ledger.
//!
//! The ledger is a per-member, non-negative credit account. Credits are
//! payments (Stripe recurring, Stripe one-shot, admin-logged cash); debits are
//! periodic dues and the rare refund/adjustment. Balance is `SUM(amount)` -- see
//! `DatabaseManager::user_balance` -- so these rows are the single source of
//! truth for entitlement; there is no cached balance column to drift.

use bigdecimal::BigDecimal;
use chrono::{DateTime, Utc};
use diesel::prelude::*;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Kind of ledger entry, matching the Postgres `ledger_entry_type` enum.
///
/// Open to extension: Phase 2 (metered pay-per-use tool billing) will add a
/// `ToolUsage` variant + migration value.
#[derive(
    Debug, Clone, PartialEq, Eq, Serialize, Deserialize, diesel::AsExpression, diesel::FromSqlRow,
)]
#[diesel(sql_type = crate::schema::sql_types::LedgerEntryType)]
#[serde(rename_all = "snake_case")]
pub enum LedgerEntryType {
    /// A successful Stripe payment (recurring invoice or one-shot). Credit.
    StripePayment,
    /// An admin-logged cash (or otherwise off-Stripe) payment. Credit.
    CashPayment,
    /// A period's membership dues. Debit; posted only when the balance covers it.
    DuesCharge,
    /// A Stripe refund returned to the member. Debit.
    StripeRefund,
    /// A manual admin correction. Sign depends on the amount.
    Adjustment,
    /// A metered tool-use charge (Phase 2). Debit; posted when a tool session
    /// settles.
    ToolUsage,
}

impl LedgerEntryType {
    pub fn as_str(&self) -> &'static str {
        match self {
            LedgerEntryType::StripePayment => "stripe_payment",
            LedgerEntryType::CashPayment => "cash_payment",
            LedgerEntryType::DuesCharge => "dues_charge",
            LedgerEntryType::StripeRefund => "stripe_refund",
            LedgerEntryType::Adjustment => "adjustment",
            LedgerEntryType::ToolUsage => "tool_usage",
        }
    }
}

impl diesel::serialize::ToSql<crate::schema::sql_types::LedgerEntryType, diesel::pg::Pg>
    for LedgerEntryType
{
    fn to_sql<'b>(
        &'b self,
        out: &mut diesel::serialize::Output<'b, '_, diesel::pg::Pg>,
    ) -> diesel::serialize::Result {
        use std::io::Write;
        out.write_all(self.as_str().as_bytes())?;
        Ok(diesel::serialize::IsNull::No)
    }
}

impl diesel::deserialize::FromSql<crate::schema::sql_types::LedgerEntryType, diesel::pg::Pg>
    for LedgerEntryType
{
    fn from_sql(bytes: diesel::pg::PgValue<'_>) -> diesel::deserialize::Result<Self> {
        match bytes.as_bytes() {
            b"stripe_payment" => Ok(LedgerEntryType::StripePayment),
            b"cash_payment" => Ok(LedgerEntryType::CashPayment),
            b"dues_charge" => Ok(LedgerEntryType::DuesCharge),
            b"stripe_refund" => Ok(LedgerEntryType::StripeRefund),
            b"adjustment" => Ok(LedgerEntryType::Adjustment),
            b"tool_usage" => Ok(LedgerEntryType::ToolUsage),
            _ => Err("Unrecognized ledger_entry_type variant".into()),
        }
    }
}

/// One posted ledger entry.
#[derive(Debug, Clone, Queryable, Selectable, Serialize, Deserialize)]
#[diesel(table_name = crate::schema::membership_ledger)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct MembershipLedgerEntry {
    pub id: Uuid,
    pub user_id: Uuid,
    pub entry_type: LedgerEntryType,
    /// Signed: credits positive, debits (dues/refunds) negative.
    pub amount: BigDecimal,
    pub currency: String,
    pub occurred_at: DateTime<Utc>,
    pub description: Option<String>,
    /// Stripe invoice/charge id for idempotency; NULL for manual/dues entries.
    /// Never card data.
    pub external_reference: Option<String>,
    /// The admin who posted a manual entry; NULL for system/Stripe entries.
    pub created_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
}

/// A ledger entry to insert.
#[derive(Debug, Clone, Insertable)]
#[diesel(table_name = crate::schema::membership_ledger)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct NewMembershipLedgerEntry {
    pub user_id: Uuid,
    pub entry_type: LedgerEntryType,
    pub amount: BigDecimal,
    pub currency: String,
    pub occurred_at: DateTime<Utc>,
    pub description: Option<String>,
    pub external_reference: Option<String>,
    pub created_by: Option<Uuid>,
}

/// One recorded membership renewal-cycle pass, for the admin status view.
#[derive(Debug, Clone, Queryable, Selectable, Serialize, Deserialize)]
#[diesel(table_name = crate::schema::membership_sync_runs)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct MembershipSyncRun {
    pub id: Uuid,
    pub started_at: DateTime<Utc>,
    pub finished_at: DateTime<Utc>,
    pub users_checked: i32,
    pub dues_charged: i32,
    pub lapsed: i32,
    pub errors: i32,
    pub ok: bool,
    pub error: Option<String>,
    pub created_at: DateTime<Utc>,
}

/// A renewal-cycle pass to record.
#[derive(Debug, Clone, Insertable)]
#[diesel(table_name = crate::schema::membership_sync_runs)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct NewMembershipSyncRun {
    pub started_at: DateTime<Utc>,
    pub finished_at: DateTime<Utc>,
    pub users_checked: i32,
    pub dues_charged: i32,
    pub lapsed: i32,
    pub errors: i32,
    pub ok: bool,
    pub error: Option<String>,
}

/// A membership plan (#270): what a member on it is charged, and how often.
///
/// The row marked `is_default` is the plan `[membership]` describes. Its
/// `name`, `due_amount`, `due_period` and `lapsed_role` columns are
/// placeholders and are never read: see `membership_plans::plan_terms`, the one
/// place a plan's terms are resolved.
#[derive(Debug, Clone, Queryable, Selectable, Serialize, Deserialize)]
#[diesel(table_name = crate::schema::membership_plans)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct MembershipPlan {
    pub id: Uuid,
    pub name: String,
    pub description: String,
    pub due_amount: BigDecimal,
    pub due_period: String,
    pub lapsed_role: String,
    pub offered: bool,
    pub is_default: bool,
    pub archived_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// The tier a paid-up member is raised to (#271). Appended by a later
    /// migration, so it is last here as it is in the table.
    pub member_role: String,
}

/// A plan to create. Never the default: there is one, and the migration made it.
#[derive(Debug, Clone, Insertable)]
#[diesel(table_name = crate::schema::membership_plans)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct NewMembershipPlan {
    pub name: String,
    pub description: String,
    pub due_amount: BigDecimal,
    pub due_period: String,
    pub lapsed_role: String,
    pub offered: bool,
    pub member_role: String,
}

/// The fields of a plan an edit may change; `None` leaves one as it is.
#[derive(Debug, Clone, Default, AsChangeset)]
#[diesel(table_name = crate::schema::membership_plans)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct UpdateMembershipPlan {
    pub name: Option<String>,
    pub description: Option<String>,
    pub due_amount: Option<BigDecimal>,
    pub due_period: Option<String>,
    pub lapsed_role: Option<String>,
    pub offered: Option<bool>,
    pub member_role: Option<String>,
}

/// One member's dues override (#272), live or historical. See
/// `membership_dues` for what it means for what they owe.
#[derive(Debug, Clone, Queryable, Selectable, Serialize, Deserialize)]
#[diesel(table_name = crate::schema::membership_dues_overrides)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct MembershipDuesOverride {
    pub id: Uuid,
    pub user_id: Uuid,
    /// `membership_dues::override_kind`.
    pub kind: String,
    /// Dues per period for kind `amount`; `None` for an exemption.
    pub amount: Option<BigDecimal>,
    pub reason: String,
    pub set_by: Option<Uuid>,
    pub ends_at: Option<DateTime<Utc>>,
    pub revoked_at: Option<DateTime<Utc>>,
    pub revoked_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
}

impl MembershipDuesOverride {
    /// What the dues logic needs of a row that is not revoked.
    pub fn live(&self) -> crate::membership_dues::LiveOverride {
        crate::membership_dues::LiveOverride {
            amount: self.amount.clone(),
            ends_at: self.ends_at,
        }
    }
}

/// An override to record.
#[derive(Debug, Clone, Insertable)]
#[diesel(table_name = crate::schema::membership_dues_overrides)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct NewMembershipDuesOverride {
    pub user_id: Uuid,
    pub kind: String,
    pub amount: Option<BigDecimal>,
    pub reason: String,
    pub set_by: Option<Uuid>,
    pub ends_at: Option<DateTime<Utc>>,
}

/// A role change the membership module wanted to make and held for an
/// administrator (cutover todo 4). See `membership_automation`.
#[derive(Debug, Clone, Queryable, Selectable, Serialize, Deserialize)]
#[diesel(table_name = crate::schema::membership_role_proposals)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct MembershipRoleProposal {
    pub id: Uuid,
    pub user_id: Uuid,
    /// `tier`, or `plan_role:<role id>`.
    pub change_key: String,
    /// `grant` or `removal`.
    pub kind: String,
    /// The tier now, for a tier change; the role taken back, for a removal.
    pub from_role: Option<String>,
    /// The tier proposed, for a tier change; the role granted, for a grant.
    pub to_role: Option<String>,
    /// The extra role, for a plan role change.
    pub role_id: Option<Uuid>,
    pub reason: String,
    /// `open`, `applied`, `dismissed` or `superseded`.
    pub status: String,
    /// A dismissal that still holds: the same change is not proposed again
    /// until the module has found it unwanted once.
    pub suppresses: bool,
    pub first_seen_at: DateTime<Utc>,
    pub last_seen_at: DateTime<Utc>,
    pub resolved_at: Option<DateTime<Utc>>,
    pub resolved_by: Option<Uuid>,
}

/// A proposal to record.
#[derive(Debug, Clone, Insertable)]
#[diesel(table_name = crate::schema::membership_role_proposals)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct NewMembershipRoleProposal {
    pub user_id: Uuid,
    pub change_key: String,
    pub kind: String,
    pub from_role: Option<String>,
    pub to_role: Option<String>,
    pub role_id: Option<Uuid>,
    pub reason: String,
}
