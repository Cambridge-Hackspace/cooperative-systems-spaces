DELETE FROM training_steps WHERE course = 'space';
DROP INDEX IF EXISTS training_steps_space_step_number;
ALTER TABLE training_steps DROP CONSTRAINT IF EXISTS training_steps_course_matches_tool;
ALTER TABLE training_steps DROP COLUMN course;
ALTER TABLE training_steps ALTER COLUMN tool_id SET NOT NULL;
