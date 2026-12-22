-- Revert #271's rule kind and the per-resource default. A 'has_role' rule has
-- no meaning without the kind, so it is removed (as the open_access rollback
-- did); the default returns to being decided by the resource's kind in code.
DELETE FROM access_rules WHERE kind = 'has_role';
ALTER TABLE access_rules DROP CONSTRAINT IF EXISTS access_rules_kind_check;
ALTER TABLE access_rules ADD CONSTRAINT access_rules_kind_check
    CHECK (kind IN ('role', 'user', 'card', 'open_access'));
ALTER TABLE resources DROP COLUMN default_effect;
