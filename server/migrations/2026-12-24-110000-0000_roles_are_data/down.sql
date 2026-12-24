-- Integer division floors a level that was not a multiple of ten (one set
-- between tiers after the up migration); its order relative to the seeded
-- tiers can then tie with the tier below.
UPDATE roles SET level = level / 10, updated_at = now();
ALTER TABLE roles DROP COLUMN is_tier, DROP COLUMN display_name;
