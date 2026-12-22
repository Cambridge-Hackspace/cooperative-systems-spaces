-- A role the plan alone granted has no other reason to be held: it goes.
DELETE FROM user_roles WHERE NOT by_hand;
ALTER TABLE user_roles
    DROP CONSTRAINT user_roles_has_a_source,
    DROP COLUMN by_plan,
    DROP COLUMN by_hand;
DROP TABLE membership_plan_roles;
DELETE FROM audit_event_types WHERE name IN (
    'membership_plan_roles_granted',
    'membership_plan_roles_removed',
    'membership_plan_role_refused'
);
