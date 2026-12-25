-- #298: who the onboarding gate (#297) is holding, and what they have been
-- sent. One row per held member: when the gate first held them, and the
-- emails asking them to finish (the first, then reminders). A member who
-- finishes, lapses or is released leaves the table; nothing here outlives the
-- hold.
CREATE TABLE onboarding_reminders (
    user_id UUID PRIMARY KEY REFERENCES users (id) ON DELETE CASCADE,
    held_since TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_sent_at TIMESTAMPTZ,
    sent_count INTEGER NOT NULL DEFAULT 0 CHECK (sent_count >= 0),
    -- Sent once means sent at some moment.
    CHECK ((sent_count = 0) = (last_sent_at IS NULL))
);
