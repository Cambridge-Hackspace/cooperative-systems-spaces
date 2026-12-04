-- Signing up, passes and cards (#256, part 4b).
--
-- After an anonymous visit the kiosk shows a link, as a QR code, to sign up
-- on the visitor's own phone. The link carries a single-use claim, kept here
-- only as its hash: signing up with it makes the visit the new account's.

CREATE TABLE visit_claims (
    token_hash TEXT PRIMARY KEY CHECK (token_hash ~ '^[0-9a-f]{64}$'),
    visit_id UUID NOT NULL REFERENCES visits (id) ON DELETE CASCADE,
    expires_at TIMESTAMPTZ NOT NULL,
    used_at TIMESTAMPTZ,
    user_id UUID REFERENCES users(id) ON DELETE SET NULL
);

-- A pass: an account credential, a random code shown once -- on the
-- member's screen, or printed on their name label -- and kept here only as
-- its hash. The kiosk reads it with its camera, as its reader reads a card.
-- Issued only to an account whose email is verified; one live at a time.
CREATE TABLE passes (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    token_hash TEXT NOT NULL UNIQUE CHECK (token_hash ~ '^[0-9a-f]{64}$'),
    issued_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    revoked_at TIMESTAMPTZ
);
CREATE INDEX passes_user_idx ON passes (user_id);

-- A kiosk set to take a card next: registering it to the member a pass or
-- card recognized there, for the next minute.
CREATE TABLE kiosk_card_registrations (
    kiosk_id UUID PRIMARY KEY REFERENCES visitor_kiosks (id) ON DELETE CASCADE,
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    expires_at TIMESTAMPTZ NOT NULL,
    -- What became of it, for the display to say: registered, or the card
    -- already belongs to an account (which is not said).
    outcome TEXT CHECK (outcome IN ('registered', 'taken'))
);

INSERT INTO audit_event_types (name) VALUES
    ('visit_claimed'),
    ('pass_issued'),
    ('pass_revoked'),
    ('visitor_card_registered');
