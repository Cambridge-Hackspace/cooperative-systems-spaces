DELETE FROM audit_event_types WHERE name IN ('visit_held', 'visit_released', 'visits_swept');
DELETE FROM role_permissions WHERE permission_key = 'visitors.hold';
DELETE FROM permissions WHERE key = 'visitors.hold';
DROP TABLE visit_tombstones;
ALTER TABLE visits
    DROP CONSTRAINT visits_hold_is_whole,
    DROP COLUMN media_removed_at,
    DROP COLUMN hold_reason,
    DROP COLUMN held_by,
    DROP COLUMN held_at;
