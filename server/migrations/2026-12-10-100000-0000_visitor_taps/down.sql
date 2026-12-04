DELETE FROM audit_event_types WHERE name = 'visitor_kiosk_tap';
ALTER TABLE visit_agreements DROP COLUMN carried_from;
ALTER TABLE visits DROP COLUMN host_user_id;
ALTER TABLE visits DROP COLUMN user_id;
ALTER TABLE visitor_kiosks DROP COLUMN host_tap;
DROP TABLE kiosk_taps;
