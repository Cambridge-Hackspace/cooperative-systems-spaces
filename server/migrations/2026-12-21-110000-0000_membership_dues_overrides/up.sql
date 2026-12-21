-- Per-member dues overrides (#272).
--
-- A plan says what its members pay. An override says what ONE member pays
-- instead: another amount, or nothing at all. It is a decision about a person,
-- so it carries a reason and who made it, and it may carry an end.
--
-- Rows are history. Setting a new override, or removing one, stamps the old
-- row `revoked_at` and keeps it; the partial unique index allows a member one
-- row that is not revoked. An override whose `ends_at` has passed is not
-- revoked, only over: the dues logic stops applying it from that moment.
CREATE TABLE membership_dues_overrides (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id UUID NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('amount', 'exempt')),
    -- Dues per period of the member's plan, for kind 'amount'. Never zero:
    -- owing nothing is kind 'exempt', said outright.
    amount NUMERIC(12, 2),
    reason TEXT NOT NULL CHECK (btrim(reason) <> ''),
    set_by UUID REFERENCES users (id) ON DELETE SET NULL,
    ends_at TIMESTAMPTZ,
    revoked_at TIMESTAMPTZ,
    revoked_by UUID REFERENCES users (id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT membership_dues_overrides_amount_matches_kind CHECK (
        (kind = 'amount' AND amount IS NOT NULL AND amount > 0)
        OR (kind = 'exempt' AND amount IS NULL)
    )
);

CREATE UNIQUE INDEX membership_dues_overrides_one_live_idx
    ON membership_dues_overrides (user_id) WHERE revoked_at IS NULL;
CREATE INDEX membership_dues_overrides_user_idx
    ON membership_dues_overrides (user_id, created_at DESC);

INSERT INTO audit_event_types (name) VALUES
    ('membership_dues_override_set'),
    ('membership_dues_override_removed');
