-- Membership plans (#271): the tier a plan grants.
--
-- Until now every plan granted `membership.member_role`. A plan now names its
-- own tier, so a supporter plan can grant less than a full membership does.
-- The default plan's is still the configuration's (see
-- `membership_plans::plan_terms`); its column is a placeholder like its other
-- terms. Existing plans granted the configured role, which on every deployment
-- so far is 'active'; a deployment that configured another tier re-saves its
-- plans.
ALTER TABLE membership_plans ADD COLUMN member_role TEXT NOT NULL DEFAULT 'active';
