-- #271 (option B): rules that match "holds this role", and one default for every
-- resource.
--
-- Doors and tools are the same kind of thing. Until now the code decided "what
-- happens when no rule matches" by the resource's kind: a door was restricted
-- (doors.rs hard-coded DefaultEffect::Restricted) and a tool was open
-- (user_is_authorized_for_tool hard-coded DefaultEffect::Open and handed the
-- engine no rules at all, so a rule on a tool did nothing). The default is now
-- a property of the resource, and the backfill keeps today's behaviour exactly:
-- every existing door restricted, every existing tool open.
--
-- 'has_role' matches a principal who holds the named role, directly or through
-- a role that inherits it -- as opposed to 'role', which means "this role's
-- level or higher". A plan's extra roles (#271) are useful only through it.
-- The kind CHECK on access_rules is an inline column constraint, so Postgres
-- named it access_rules_kind_check. ASCII-only.
ALTER TABLE resources
    ADD COLUMN default_effect TEXT NOT NULL DEFAULT 'restricted'
    CHECK (default_effect IN ('open', 'restricted'));

UPDATE resources SET default_effect = 'open' WHERE kind = 'tool';

ALTER TABLE access_rules DROP CONSTRAINT IF EXISTS access_rules_kind_check;
ALTER TABLE access_rules ADD CONSTRAINT access_rules_kind_check
    CHECK (kind IN ('role', 'has_role', 'user', 'card', 'open_access'));
