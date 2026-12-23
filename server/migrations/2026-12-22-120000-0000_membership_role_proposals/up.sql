-- Membership role automation (cutover todo 4): every role change the
-- membership module makes on its own (a payment raising a tier, a lapse
-- lowering it, a plan's extra role granted or taken back) is first put to a
-- rule. Automatic applies it as before; shadow records it here as a proposal
-- for an administrator to apply or dismiss; off does neither.
--
-- Rules have a scope. This migration creates the table for all three scopes
-- the design has (everyone, a role, one person) but the server accepts only
-- `everyone` for now. No row means automatic, so nothing changes on deploy.
CREATE TABLE membership_automation_rules (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    scope_kind TEXT NOT NULL CHECK (scope_kind IN ('everyone', 'role', 'user')),
    scope_id UUID,
    kind TEXT NOT NULL CHECK (kind IN ('grant', 'removal')),
    mode TEXT NOT NULL CHECK (mode IN ('off', 'shadow', 'automatic')),
    updated_by UUID REFERENCES users (id) ON DELETE SET NULL,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT membership_automation_rules_scope CHECK (
        (scope_kind = 'everyone') = (scope_id IS NULL)
    )
);
CREATE UNIQUE INDEX membership_automation_rules_one_per_scope
    ON membership_automation_rules (scope_kind, coalesce(scope_id, '00000000-0000-0000-0000-000000000000'), kind);

-- One row per proposed change. `change_key` names what would change: 'tier'
-- for the member's tier, 'plan_role:<role id>' for one extra role. At most one
-- proposal per person and change is open at a time; a change proposed again
-- refreshes `last_seen_at`. A proposal ends applied, dismissed, or superseded
-- (the change is no longer wanted, or another one replaced it).
--
-- A dismissal holds (`suppresses`) until the module next finds that change
-- unwanted, so dismissing a lapse that is re-evaluated every day does not
-- bring it back every day.
CREATE TABLE membership_role_proposals (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id UUID NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    change_key TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('grant', 'removal')),
    from_role TEXT,
    to_role TEXT,
    role_id UUID REFERENCES roles (id) ON DELETE CASCADE,
    reason TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'open'
        CHECK (status IN ('open', 'applied', 'dismissed', 'superseded')),
    suppresses BOOLEAN NOT NULL DEFAULT FALSE,
    first_seen_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_seen_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    resolved_at TIMESTAMPTZ,
    resolved_by UUID REFERENCES users (id) ON DELETE SET NULL,
    CONSTRAINT membership_role_proposals_resolution CHECK (
        (status = 'open') = (resolved_at IS NULL)
    ),
    CONSTRAINT membership_role_proposals_only_dismissals_suppress CHECK (
        NOT suppresses OR status = 'dismissed'
    )
);
CREATE UNIQUE INDEX membership_role_proposals_one_open
    ON membership_role_proposals (user_id, change_key) WHERE status = 'open';
CREATE INDEX membership_role_proposals_by_status
    ON membership_role_proposals (status, first_seen_at);

INSERT INTO audit_event_types (name) VALUES
    ('membership_role_change_proposed'),
    ('membership_role_change_dismissed'),
    ('membership_proposals_digest'),
    ('membership_automation_changed');
