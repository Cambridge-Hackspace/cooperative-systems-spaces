DELETE FROM audit_event_types WHERE name IN (
    'visit_claimed', 'pass_issued', 'pass_revoked', 'visitor_card_registered');
DROP TABLE kiosk_card_registrations;
DROP TABLE passes;
DROP TABLE visit_claims;
