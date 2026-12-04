-- Reading the visits (#256, part 6). Two permissions, because a visit's
-- signature and photo are more sensitive than the list of who came in: the
-- record of a visit, and what was drawn and photographed. Every view of the
-- second is audited, naming who looked.

INSERT INTO permissions (key, description) VALUES
    ('visitors.read', 'See the visits made at the visitor kiosks, and what each agreed to'),
    ('visitors.media', 'See the signature and security photo of a visit (every view is recorded)');
INSERT INTO role_permissions (role_id, permission_key)
SELECT r.id, 'visitors.read' FROM roles r WHERE r.name = 'admin';
INSERT INTO role_permissions (role_id, permission_key)
SELECT r.id, 'visitors.media' FROM roles r WHERE r.name = 'admin';

INSERT INTO audit_event_types (name) VALUES ('visit_media_viewed');

CREATE INDEX visits_kiosk_created_at_idx ON visits (kiosk_id, created_at DESC);
