-- Membership plans (#269, part 1: #270).
--
-- Until now the membership module knew one plan, spelled out in the config
-- file: one dues amount, one period, one lapsed role. A plan is now a row, and
-- a member is on one.
--
-- Exactly one plan is the default, and it is the one the config file still
-- describes: its amount, period, name and lapsed role are read from
-- [membership] every time they are needed, so a deployment that upgrades and
-- changes nothing charges what it charged before. The default row exists so
-- that everything that hangs off a plan has one row to hang off; the columns
-- it does not use hold placeholders the CHECK below permits only for it.
CREATE TABLE membership_plans (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    name TEXT NOT NULL CHECK (btrim(name) <> ''),
    description TEXT NOT NULL DEFAULT '',
    -- Dues per period. Never zero for a plan someone can be charged on: a
    -- plan with no dues is not a discount, it is an exemption, and that is a
    -- per-member decision recorded with a reason (#272).
    due_amount NUMERIC(12, 2) NOT NULL,
    due_period TEXT NOT NULL DEFAULT 'monthly'
        CHECK (due_period IN ('monthly', 'quarterly', 'yearly')),
    -- The tier role a member of this plan drops to when they lapse.
    lapsed_role TEXT NOT NULL DEFAULT 'historical',
    -- Whether members may choose this plan themselves. A plan that is not
    -- offered is given by an admin: a grandfathered or hardship rate.
    offered BOOLEAN NOT NULL DEFAULT FALSE,
    is_default BOOLEAN NOT NULL DEFAULT FALSE,
    -- An archived plan takes no new members; the ones it has stay on it.
    archived_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT membership_plans_dues_positive CHECK (is_default OR due_amount > 0),
    CONSTRAINT membership_plans_default_is_live CHECK (NOT is_default OR archived_at IS NULL)
);

-- Names are how people tell plans apart, so they are unique without regard
-- to case; and there is one default, not zero and not two.
CREATE UNIQUE INDEX membership_plans_name_idx ON membership_plans (lower(name));
CREATE UNIQUE INDEX membership_plans_one_default_idx ON membership_plans (is_default) WHERE is_default;

INSERT INTO membership_plans (name, description, due_amount, offered, is_default)
VALUES ('(server configuration)', 'The plan described by the server configuration.', 0, TRUE, TRUE);

-- NULL means the default plan, which is what every existing member is on.
-- RESTRICT: a plan with members is archived, never deleted out from under them.
ALTER TABLE users ADD COLUMN membership_plan_id UUID REFERENCES membership_plans (id) ON DELETE RESTRICT;
CREATE INDEX users_membership_plan_idx ON users (membership_plan_id) WHERE membership_plan_id IS NOT NULL;

COMMENT ON COLUMN users.membership_plan_id IS
    'The membership plan this user is on. NULL means the default plan.';

INSERT INTO audit_event_types (name) VALUES
    ('membership_plan_changed'),
    ('membership_plan_assigned');
