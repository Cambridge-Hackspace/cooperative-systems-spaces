-- Name labels through BAM! (#256, part 7). A label that did not print does
-- not undo the visit; it is recorded, so a printer that keeps failing is
-- noticed rather than learned of from visitors without labels.
INSERT INTO audit_event_types (name) VALUES ('visit_label_failed');
