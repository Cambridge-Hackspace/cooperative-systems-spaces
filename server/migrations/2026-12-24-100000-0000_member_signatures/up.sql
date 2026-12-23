-- #296: training steps completed by signing documents from a pool, on the page.
--
-- The pool is the document store the visitor kiosk already has (#256):
-- versions the database refuses to change, Markdown rendered to the HTML
-- shown, a digest over title and HTML. A document now says who it is for, so
-- one waiver can serve visitors and members, or each can have their own.
-- ASCII-only.

ALTER TABLE visitor_documents
    ADD COLUMN audience TEXT NOT NULL DEFAULT 'visitors'
    CHECK (audience IN ('visitors', 'members', 'both'));

-- When a member document's wording changes: true, every member signs the new
-- version (a signature to an older one no longer counts); false, signatures
-- already made stand and only people who have not signed see the new one.
ALTER TABLE visitor_documents
    ADD COLUMN members_sign_again BOOLEAN NOT NULL DEFAULT true;

-- A step is completed one of two ways: the ways that exist (a trainer's
-- sign-off, or the member's own confirmation), or by signing its documents.
-- A signing step is never self-attested and never assessed: signing IS its
-- completion, and nothing else may record it.
ALTER TABLE training_steps
    ADD COLUMN kind TEXT NOT NULL DEFAULT 'standard'
    CHECK (kind IN ('standard', 'signature'));
ALTER TABLE training_steps
    ADD COLUMN signature_methods TEXT NOT NULL DEFAULT 'either'
    CHECK (signature_methods IN ('typed', 'drawn', 'either'));
ALTER TABLE training_steps ADD CONSTRAINT training_steps_signature_is_its_own_completion
    CHECK (kind <> 'signature' OR (NOT self_attestable AND NOT requires_assessment));

-- Which documents a signing step asks for, in order. Removing a document from
-- a step deletes this row and nothing else: signatures to it stay.
CREATE TABLE training_step_documents (
    training_step_id UUID NOT NULL REFERENCES training_steps(id) ON DELETE CASCADE,
    document_id UUID NOT NULL REFERENCES visitor_documents(id) ON DELETE RESTRICT,
    position INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (training_step_id, document_id)
);

-- One signature: who, to exactly which version (and its digest), how, and
-- from where. Evidence, so never changed or removed, by the application or --
-- through the trigger below -- the database. Only user_id may change, for a
-- merge of two accounts (user_merge.rs) moves a person's signatures with them.
CREATE TABLE member_signatures (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    training_step_id UUID REFERENCES training_steps(id) ON DELETE SET NULL,
    document_id UUID NOT NULL REFERENCES visitor_documents(id) ON DELETE RESTRICT,
    version_id UUID NOT NULL REFERENCES visitor_document_versions(id) ON DELETE RESTRICT,
    sha256 TEXT NOT NULL CHECK (sha256 ~ '^[0-9a-f]{64}$'),
    method TEXT NOT NULL CHECK (method IN ('typed', 'drawn')),
    typed_name TEXT CHECK (typed_name IS NULL OR length(typed_name) BETWEEN 1 AND 200),
    drawing_png BYTEA CHECK (drawing_png IS NULL OR length(drawing_png) BETWEEN 1 AND 262144),
    ip TEXT,
    user_agent TEXT,
    signed_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK ((method = 'typed') = (typed_name IS NOT NULL)),
    CHECK ((method = 'drawn') = (drawing_png IS NOT NULL))
);

CREATE INDEX idx_member_signatures_user ON member_signatures (user_id, document_id);

CREATE FUNCTION member_signatures_are_immutable() RETURNS trigger AS $$
BEGIN
    IF TG_OP = 'DELETE'
        OR NEW.id IS DISTINCT FROM OLD.id
        OR NEW.training_step_id IS DISTINCT FROM OLD.training_step_id
        OR NEW.document_id IS DISTINCT FROM OLD.document_id
        OR NEW.version_id IS DISTINCT FROM OLD.version_id
        OR NEW.sha256 IS DISTINCT FROM OLD.sha256
        OR NEW.method IS DISTINCT FROM OLD.method
        OR NEW.typed_name IS DISTINCT FROM OLD.typed_name
        OR NEW.drawing_png IS DISTINCT FROM OLD.drawing_png
        OR NEW.ip IS DISTINCT FROM OLD.ip
        OR NEW.user_agent IS DISTINCT FROM OLD.user_agent
        OR NEW.signed_at IS DISTINCT FROM OLD.signed_at
    THEN
        RAISE EXCEPTION 'member signatures are immutable';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER member_signatures_immutable
    BEFORE UPDATE OR DELETE ON member_signatures
    FOR EACH ROW EXECUTE FUNCTION member_signatures_are_immutable();

INSERT INTO permissions (key, description) VALUES
    ('member_documents.view_signatures', 'See any member''s signatures to the membership documents');
INSERT INTO role_permissions (role_id, permission_key)
SELECT r.id, 'member_documents.view_signatures' FROM roles r WHERE r.name = 'admin';

INSERT INTO audit_event_types (name) VALUES
    ('member_document_signed');
