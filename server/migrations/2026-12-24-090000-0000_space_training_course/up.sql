-- #295: a training course for the space, not only for a tool.
--
-- Onboarding (#294) is training for the space itself: sign the membership
-- documents, perhaps a staff-led tour. Until now every training step belonged
-- to a tool (tool_id NOT NULL). A step now belongs to one course: a tool's
-- (course = 'tool', tool_id set) or the space's (course = 'space', tool_id
-- NULL). The CHECK ties the two together, so no step is ever both or neither.
--
-- Every tool query filters on tool_id = <a tool>, which a NULL never equals,
-- so a space step cannot leak into a tool's course and no tool query changes.
-- ASCII-only.

ALTER TABLE training_steps ALTER COLUMN tool_id DROP NOT NULL;

ALTER TABLE training_steps
    ADD COLUMN course TEXT NOT NULL DEFAULT 'tool'
    CHECK (course IN ('tool', 'space'));

ALTER TABLE training_steps ALTER COLUMN course DROP DEFAULT;

ALTER TABLE training_steps ADD CONSTRAINT training_steps_course_matches_tool
    CHECK ((course = 'tool') = (tool_id IS NOT NULL));

-- UNIQUE (tool_id, step_number) never fires for NULL tool_ids, so the space
-- course needs its own: one step per number.
CREATE UNIQUE INDEX training_steps_space_step_number
    ON training_steps (step_number) WHERE course = 'space';
