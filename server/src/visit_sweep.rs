//! The visitor kiosk's retention sweep (#256, part 5).
//!
//! Once a day -- and when an admin runs it -- removes what visits are kept for
//! no longer: their signatures and photos after `[visitors] keep_signatures`
//! and `keep_photos`, the visits themselves after `keep_visits`, each leaving
//! a tombstone. A visit an admin has held is kept whole. Settings left empty
//! keep that kind forever, so a space that sets nothing loses nothing.

use std::sync::Arc;

use crate::config::ConfigManager;
use crate::database::{DatabaseError, DatabaseManager, SweepCounts};
use crate::models::{AuditEventType, NewAuditLog};
use crate::visits::{cutoff, parse_retention};

pub struct VisitSweep {
    db: Arc<DatabaseManager>,
    config: Arc<ConfigManager>,
}

impl VisitSweep {
    pub fn new(db: Arc<DatabaseManager>, config: Arc<ConfigManager>) -> Self {
        Self { db, config }
    }

    /// One pass; what it removed. Nothing while the kiosk is off. `actor` is
    /// the admin who ran it, `None` for the daily run.
    pub fn sweep_once(&self, actor: Option<uuid::Uuid>) -> Result<SweepCounts, DatabaseError> {
        let cfg = self.config.get_config().visitors.clone();
        if !cfg.enabled {
            return Ok(SweepCounts::default());
        }
        // Checked at boot (`require_key`); a setting broken by a reload since
        // is read as keep-forever, so a typo never deletes anything.
        let keep = |value: &str| parse_retention(value).unwrap_or(None);
        let now = chrono::Utc::now();
        let counts = self.db.sweep_visits(
            cutoff(now, keep(&cfg.keep_visits)),
            cutoff(now, keep(&cfg.keep_signatures)),
            cutoff(now, keep(&cfg.keep_photos)),
        )?;
        if counts != SweepCounts::default() || actor.is_some() {
            if let Err(e) = self.db.create_audit_log(&NewAuditLog {
                event_type: AuditEventType::VisitsSwept.as_str().to_string(),
                user_id: actor,
                actor_id: actor,
                event_data: serde_json::json!({
                    "visits": counts.visits,
                    "signatures": counts.signatures,
                    "photos": counts.photos,
                }),
                ip_address: None,
                user_agent: None,
            }) {
                tracing::error!("Failed to write visits_swept audit log: {e}");
            }
        }
        Ok(counts)
    }
}
