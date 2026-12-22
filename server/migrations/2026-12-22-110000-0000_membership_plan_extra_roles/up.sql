-- Membership plans (#271, part 2): the extra roles a plan grants, and where
-- each of a member's roles came from.
--
-- A plan already names its tier. It may now also name any number of extra
-- roles ("wood shop", "storage"), granted while the member is enrolled and
-- taken back when they are not. The module must take back exactly what it
-- gave, so a role assignment records its source: given by hand, granted by
-- the member's plan, or both. A row exists while either is true.
--
-- Every assignment that exists today was made by hand (the module has only
-- ever written tiers, which it manages by level, not by these markers), so
-- the backfill is by_hand for all of them.
CREATE TABLE membership_plan_roles (
    plan_id UUID NOT NULL REFERENCES membership_plans (id) ON DELETE CASCADE,
    role_id UUID NOT NULL REFERENCES roles (id) ON DELETE CASCADE,
    PRIMARY KEY (plan_id, role_id)
);

ALTER TABLE user_roles
    ADD COLUMN by_hand BOOLEAN NOT NULL DEFAULT TRUE,
    ADD COLUMN by_plan BOOLEAN NOT NULL DEFAULT FALSE,
    ADD CONSTRAINT user_roles_has_a_source CHECK (by_hand OR by_plan);

COMMENT ON COLUMN user_roles.by_hand IS
    'An administrator gave this role. The membership module never clears it.';
COMMENT ON COLUMN user_roles.by_plan IS
    'The member''s plan granted this role; it goes when the plan stops granting it.';

INSERT INTO audit_event_types (name) VALUES
    ('membership_plan_roles_granted'),
    ('membership_plan_roles_removed'),
    ('membership_plan_role_refused');
