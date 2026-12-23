DELETE FROM membership_automation_rules WHERE scope_kind <> 'everyone';
ALTER TABLE membership_automation_rules
    DROP CONSTRAINT membership_automation_rules_scope_id_fkey,
    DROP CONSTRAINT membership_automation_rules_scope_kind_check,
    DROP CONSTRAINT membership_automation_rules_scope;
ALTER TABLE membership_automation_rules
    ADD CONSTRAINT membership_automation_rules_scope_kind_check
        CHECK (scope_kind IN ('everyone', 'role', 'user')),
    ADD CONSTRAINT membership_automation_rules_scope
        CHECK ((scope_kind = 'everyone') = (scope_id IS NULL));
ALTER TABLE user_stripe_customers DROP COLUMN link_source;
