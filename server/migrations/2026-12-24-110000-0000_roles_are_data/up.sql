-- Roles are data, not names in code (#301).
--
-- display_name is what people see; `name` stays the stable key that access
-- rules, plans and configuration refer to, so relabelling a role is an edit
-- here and breaks nothing.
--
-- is_tier marks the roles a member holds exactly one of (their primary role).
-- The five seeded tiers are the only tiers today; an administrator may create
-- more.
--
-- Levels are spread out by ten so a new tier can sit between two existing
-- ones (an onboarding tier below active, #297). Order is preserved, and no
-- other table stores a level: access rules name a role and resolve its level
-- when they are evaluated.
ALTER TABLE roles
    ADD COLUMN display_name TEXT
        CHECK (display_name IS NULL OR length(btrim(display_name)) BETWEEN 1 AND 80),
    ADD COLUMN is_tier BOOLEAN NOT NULL DEFAULT false;

UPDATE roles SET is_tier = true, updated_at = now()
 WHERE name IN ('guest', 'historical', 'active', 'staff', 'admin');

-- The labels the frontend showed for the seeded tiers until now.
UPDATE roles SET display_name = initcap(name), updated_at = now()
 WHERE name IN ('guest', 'historical', 'active', 'staff', 'admin');

UPDATE roles SET level = level * 10, updated_at = now();
