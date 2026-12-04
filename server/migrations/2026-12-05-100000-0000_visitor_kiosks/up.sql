-- The visitor kiosk (#256, part 2): the kiosk itself, and the visits made at
-- it.
--
-- A kiosk is a resource, as a door and a tool are: one resource model. Its
-- display -- a browser on a tablet or an old laptop -- is a space device that
-- declares the `kiosk` role and is bound to it in that role, so it reaches
-- the kiosk's endpoints with its own device token and nothing else.

ALTER TABLE resources DROP CONSTRAINT resources_kind_check;
ALTER TABLE resources ADD CONSTRAINT resources_kind_check
    CHECK (kind IN ('door', 'tool', 'kiosk'));

-- A display is bound to its kiosk in the `kiosk` role. Re-stated in full, as
-- checks/tests/text_check_vocabularies_match.rs reads the last migration
-- naming this constraint and holds it to `binding_role::ALL`.
ALTER TABLE device_bindings DROP CONSTRAINT device_bindings_role_check;
ALTER TABLE device_bindings ADD CONSTRAINT device_bindings_role_check
    CHECK (role IN ('reader', 'power', 'sensor', 'edge', 'strike', 'kiosk'));

-- The kiosk subtype: shares its id with its resources row, as doors and tools
-- do, and is removed with it.
CREATE TABLE visitor_kiosks (
    id UUID PRIMARY KEY
        REFERENCES resources (id) ON DELETE CASCADE DEFERRABLE INITIALLY DEFERRED,
    name TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 120),
    place_id UUID REFERENCES places (id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- One visit: who signed in, when and where. The server's time is the record;
-- the kiosk's own clock is kept beside it, never trusted. A kiosk with visits
-- is not removed: they are the record of who came in.
CREATE TABLE visits (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    kiosk_id UUID NOT NULL REFERENCES visitor_kiosks (id) ON DELETE RESTRICT,
    place_id UUID REFERENCES places (id) ON DELETE SET NULL,
    visitor_name TEXT NOT NULL CHECK (length(visitor_name) BETWEEN 1 AND 120),
    email TEXT,
    phone TEXT,
    minor BOOLEAN NOT NULL DEFAULT false,
    -- Who signed for a minor; NULL when the visitor signed for themselves.
    guardian_name TEXT CHECK (guardian_name IS NULL OR length(guardian_name) BETWEEN 1 AND 120),
    client_time TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (guardian_name IS NULL OR minor)
);

CREATE INDEX visits_created_at_idx ON visits (created_at DESC);

-- What a visit agreed to: one row per document the kiosk showed, naming the
-- exact version and the digest of what was shown. Versions are immutable, so
-- what was agreed to can always be read back and checked against the digest.
CREATE TABLE visit_agreements (
    visit_id UUID NOT NULL REFERENCES visits (id) ON DELETE CASCADE,
    document_id UUID NOT NULL REFERENCES visitor_documents (id) ON DELETE RESTRICT,
    version_id UUID NOT NULL REFERENCES visitor_document_versions (id) ON DELETE RESTRICT,
    sha256 TEXT NOT NULL CHECK (sha256 ~ '^[0-9a-f]{64}$'),
    answer TEXT NOT NULL CHECK (answer IN ('agreed', 'yes', 'no', 'shown')),
    PRIMARY KEY (visit_id, document_id)
);

-- What was drawn (and, from part 3, photographed), sealed with
-- [visitors] media_key and bound to its visit and kind
-- (server/src/visits.rs). Kept out of the visit row so that reading visits
-- never carries it.
CREATE TABLE visit_media (
    visit_id UUID NOT NULL REFERENCES visits (id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('signature', 'photo')),
    sealed BYTEA NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (visit_id, kind)
);

INSERT INTO permissions (key, description) VALUES
    ('visitor_kiosks.manage', 'Set up the visitor kiosks and pair their displays');
INSERT INTO role_permissions (role_id, permission_key)
SELECT r.id, 'visitor_kiosks.manage' FROM roles r WHERE r.name = 'admin';

INSERT INTO audit_event_types (name) VALUES
    ('visitor_kiosk_created'),
    ('visitor_kiosk_updated'),
    ('visit_recorded');
