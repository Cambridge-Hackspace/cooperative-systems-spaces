-- A card at the visitor kiosk (#256, part 4a). A reader bound to a kiosk in
-- the `reader` role reports each tap here, and the kiosk's display picks it
-- up: a member recognized, so they are asked only what is new, changed or
-- expired for them; or, where the kiosk asks for one, the member a visitor
-- has come to see.

CREATE TABLE kiosk_taps (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    kiosk_id UUID NOT NULL REFERENCES visitor_kiosks (id) ON DELETE CASCADE,
    -- NULL: a card nobody holds.
    user_id UUID REFERENCES users(id) ON DELETE CASCADE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    -- When the display took it: a tap is used once.
    taken_at TIMESTAMPTZ
);
CREATE INDEX kiosk_taps_kiosk_created_idx ON kiosk_taps (kiosk_id, created_at DESC);

-- Whether a kiosk asks for the member being visited to tap their card.
ALTER TABLE visitor_kiosks ADD COLUMN host_tap TEXT NOT NULL DEFAULT 'off'
    CHECK (host_tap IN ('off', 'optional', 'required'));

-- Who a visit was: the member whose card was tapped, when one was. And who
-- they came to see, when the kiosk asks.
ALTER TABLE visits ADD COLUMN user_id UUID REFERENCES users(id) ON DELETE SET NULL;
ALTER TABLE visits ADD COLUMN host_user_id UUID REFERENCES users(id) ON DELETE SET NULL;

-- An agreement carried from an earlier visit of the same member, to the same
-- version, still within the document's agreement period: the visit that
-- made it. NULL for one made at this visit.
ALTER TABLE visit_agreements ADD COLUMN carried_from UUID REFERENCES visits (id) ON DELETE SET NULL;

INSERT INTO audit_event_types (name) VALUES ('visitor_kiosk_tap');
