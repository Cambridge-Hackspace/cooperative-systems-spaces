DROP INDEX visits_kiosk_created_at_idx;
DELETE FROM audit_event_types WHERE name = 'visit_media_viewed';
DELETE FROM role_permissions WHERE permission_key IN ('visitors.read', 'visitors.media');
DELETE FROM permissions WHERE key IN ('visitors.read', 'visitors.media');
