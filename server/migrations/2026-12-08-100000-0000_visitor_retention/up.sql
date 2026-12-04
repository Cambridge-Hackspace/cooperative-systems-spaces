-- Retention and holds (#256, part 5). A daily sweep removes what visits are
-- kept for no longer: their signatures and photos after [visitors]
-- keep_signatures and keep_photos, and the visits themselves after
-- keep_visits. A visit an admin holds -- an incident -- is kept whole.

ALTER TABLE visits
    ADD COLUMN held_at TIMESTAMPTZ,
    ADD COLUMN held_by UUID REFERENCES users(id) ON DELETE SET NULL,
    ADD COLUMN hold_reason TEXT,
    -- When the sweep last removed media from this visit, so its record says
    -- so rather than showing a visit that simply has none.
    ADD COLUMN media_removed_at TIMESTAMPTZ,
    ADD CONSTRAINT visits_hold_is_whole
        CHECK ((held_at IS NULL) = (hold_reason IS NULL));

-- A visit removed by retention leaves this: that there was one, when, where,
-- and when and why it was removed. Nothing about who: a record that has
-- simply vanished looks the same as one that never existed.
CREATE TABLE visit_tombstones (
    visit_id UUID PRIMARY KEY,
    kiosk_id UUID REFERENCES visitor_kiosks (id) ON DELETE SET NULL,
    visited_at TIMESTAMPTZ NOT NULL,
    removed_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    reason TEXT NOT NULL CHECK (reason IN ('retention'))
);

INSERT INTO permissions (key, description) VALUES
    ('visitors.hold', 'Hold visits against retention, release them, and run the retention sweep');
INSERT INTO role_permissions (role_id, permission_key)
SELECT r.id, 'visitors.hold' FROM roles r WHERE r.name = 'admin';

INSERT INTO audit_event_types (name) VALUES
    ('visit_held'),
    ('visit_released'),
    ('visits_swept');
