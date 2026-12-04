DELETE FROM audit_event_types WHERE name IN (
    'visitor_kiosk_created', 'visitor_kiosk_updated', 'visit_recorded');
DELETE FROM role_permissions WHERE permission_key = 'visitor_kiosks.manage';
DELETE FROM permissions WHERE key = 'visitor_kiosks.manage';
DROP TABLE visit_media;
DROP TABLE visit_agreements;
DROP TABLE visits;
DELETE FROM device_bindings WHERE role = 'kiosk';
ALTER TABLE device_bindings DROP CONSTRAINT device_bindings_role_check;
ALTER TABLE device_bindings ADD CONSTRAINT device_bindings_role_check
    CHECK (role IN ('reader', 'power', 'sensor', 'edge', 'strike'));
DELETE FROM resources WHERE kind = 'kiosk';
DROP TABLE visitor_kiosks;
ALTER TABLE resources DROP CONSTRAINT resources_kind_check;
ALTER TABLE resources ADD CONSTRAINT resources_kind_check
    CHECK (kind IN ('door', 'tool'));
