-- The documents a visitor reads at the visitor kiosk (#256): the guest
-- expectations, a liability waiver, image consent, the security-photo notice,
-- or whatever a space configures. Admins write them; each save is a new,
-- immutable version, so what a visitor agreed to can always be shown.

CREATE TABLE visitor_documents (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    -- How the kiosk and the API name it; never changes once made.
    slug TEXT NOT NULL UNIQUE CHECK (slug ~ '^[a-z0-9][a-z0-9_-]{0,63}$'),
    -- The order the kiosk shows the documents in, lowest first.
    position INTEGER NOT NULL DEFAULT 0,
    -- How long an agreement to it lasts, in days, before a returning visitor
    -- must agree again. NULL: until its wording changes.
    agreement_days INTEGER CHECK (agreement_days IS NULL OR agreement_days > 0),
    -- Retired documents are no longer shown; their versions are kept.
    retired_at TIMESTAMPTZ,
    created_by UUID REFERENCES users(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- Append-only. The current version of a document is its highest `version`.
-- What a visitor is asked is all here: the title, the kind of answer, and
-- the text, as Markdown and as the HTML the kiosk shows. `sha256` is over
-- the title and that HTML (see server/src/visitor_documents.rs), and is what
-- a visit records alongside the version it agreed to.
CREATE TABLE visitor_document_versions (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    document_id UUID NOT NULL REFERENCES visitor_documents(id) ON DELETE RESTRICT,
    version BIGINT NOT NULL CHECK (version > 0),
    title TEXT NOT NULL CHECK (length(title) BETWEEN 1 AND 200),
    -- required: the visitor must agree to go on. choice: a yes or no, both
    -- valid. notice: shown, nothing asked.
    kind TEXT NOT NULL CHECK (kind IN ('required', 'choice', 'notice')),
    body_markdown TEXT NOT NULL,
    body_html TEXT NOT NULL,
    sha256 TEXT NOT NULL CHECK (sha256 ~ '^[0-9a-f]{64}$'),
    created_by UUID REFERENCES users(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (document_id, version)
);

-- Versions are evidence: what a visitor was shown and asked is never changed
-- or removed. The application has no code path that would, and this makes
-- the database refuse one written later. Only created_by may change: it is
-- who wrote the version, not what it says, and merging two accounts
-- (user_merge.rs) and deleting one (ON DELETE SET NULL) both rewrite it.
CREATE FUNCTION visitor_document_versions_are_immutable() RETURNS trigger AS $$
BEGIN
    IF TG_OP = 'DELETE'
        OR NEW.id IS DISTINCT FROM OLD.id
        OR NEW.document_id IS DISTINCT FROM OLD.document_id
        OR NEW.version IS DISTINCT FROM OLD.version
        OR NEW.title IS DISTINCT FROM OLD.title
        OR NEW.kind IS DISTINCT FROM OLD.kind
        OR NEW.body_markdown IS DISTINCT FROM OLD.body_markdown
        OR NEW.body_html IS DISTINCT FROM OLD.body_html
        OR NEW.sha256 IS DISTINCT FROM OLD.sha256
        OR NEW.created_at IS DISTINCT FROM OLD.created_at
    THEN
        RAISE EXCEPTION 'visitor document versions are immutable';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER visitor_document_versions_immutable
    BEFORE UPDATE OR DELETE ON visitor_document_versions
    FOR EACH ROW EXECUTE FUNCTION visitor_document_versions_are_immutable();

INSERT INTO permissions (key, description) VALUES
    ('visitor_documents.manage', 'Write the documents visitors read and agree to at the visitor kiosk');
INSERT INTO role_permissions (role_id, permission_key)
SELECT r.id, 'visitor_documents.manage' FROM roles r WHERE r.name = 'admin';

INSERT INTO audit_event_types (name) VALUES
    ('visitor_document_created'),
    ('visitor_document_updated'),
    ('visitor_document_published');
