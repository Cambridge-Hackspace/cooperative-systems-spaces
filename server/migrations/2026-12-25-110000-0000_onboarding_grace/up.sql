-- #299: the grace period existing members get when onboarding is launched.
-- One row per member the launch moved: the moment their grace ends, fixed at
-- launch and never extended by a second launch. Until then the onboarding
-- gate (#297) does not hold them, though they are asked to finish (#298);
-- after it, it does, until they finish. Members who join after the launch
-- have no row: they follow the gate from their first payment.
CREATE TABLE onboarding_grace (
    user_id UUID PRIMARY KEY REFERENCES users (id) ON DELETE CASCADE,
    deadline TIMESTAMPTZ NOT NULL,
    granted_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CHECK (deadline >= granted_at)
);

INSERT INTO audit_event_types (name) VALUES ('membership_onboarding_launched');
