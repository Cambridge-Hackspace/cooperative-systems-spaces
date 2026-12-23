DROP TABLE membership_role_proposals;
DROP TABLE membership_automation_rules;
DELETE FROM audit_event_types WHERE name IN (
    'membership_role_change_proposed',
    'membership_role_change_dismissed',
    'membership_proposals_digest',
    'membership_automation_changed'
);
