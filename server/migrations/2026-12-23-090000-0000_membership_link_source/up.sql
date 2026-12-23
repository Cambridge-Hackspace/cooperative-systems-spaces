-- Cutover todo 5: role automation decided by how a member arrived.
--
-- Two ways in. A member who signs up through CS:S checkout is linked to their
-- Stripe customer by the checkout webhook ('checkout'); the space's existing
-- subscribers are linked by the stripe-link import ('import'). The import is
-- temporary -- legacy payers merging onto the new road -- and an
-- administrator may want its changes held for review while checkout's are not.
-- Every link existing before this migration was made by checkout.
ALTER TABLE user_stripe_customers
    ADD COLUMN link_source TEXT NOT NULL DEFAULT 'checkout'
        CONSTRAINT user_stripe_customers_link_source CHECK (link_source IN ('checkout', 'import'));
-- Every writer names it from here on.
ALTER TABLE user_stripe_customers ALTER COLUMN link_source DROP DEFAULT;

-- Rules are scoped by that source, or by one person, instead of by a role:
-- the role scope was reserved in todo 4 and never accepted by the server.
-- Precedence (person > source > everyone > automatic) is the server's.
ALTER TABLE membership_automation_rules
    DROP CONSTRAINT membership_automation_rules_scope_kind_check,
    DROP CONSTRAINT membership_automation_rules_scope;
ALTER TABLE membership_automation_rules
    ADD CONSTRAINT membership_automation_rules_scope_kind_check
        CHECK (scope_kind IN ('everyone', 'checkout', 'import', 'user')),
    ADD CONSTRAINT membership_automation_rules_scope
        CHECK ((scope_kind = 'user') = (scope_id IS NOT NULL)),
    -- A person's rule goes with them.
    ADD CONSTRAINT membership_automation_rules_scope_id_fkey
        FOREIGN KEY (scope_id) REFERENCES users (id) ON DELETE CASCADE;
