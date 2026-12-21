-- Retire membership plans. Every member returns to the one plan the config
-- file describes, which is where a NULL plan already put them.
--
-- The audit_event_types deletes are refused while audit_logs still references
-- them, and that is correct: see the membership audit migration's down.sql.
DELETE FROM audit_event_types WHERE name IN (
    'membership_plan_changed',
    'membership_plan_assigned'
);
ALTER TABLE users DROP COLUMN membership_plan_id;
DROP TABLE membership_plans;
