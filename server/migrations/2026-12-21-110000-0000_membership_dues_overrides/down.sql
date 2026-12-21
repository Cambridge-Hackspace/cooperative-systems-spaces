DELETE FROM audit_event_types
WHERE name IN ('membership_dues_override_set', 'membership_dues_override_removed');
DROP TABLE membership_dues_overrides;
