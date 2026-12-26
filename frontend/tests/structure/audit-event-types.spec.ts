import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'

/**
 * The audit log's event-type filter is a hand-written list of `<option>`s in
 * `AuditLogTable.vue`. The set of event types the server can actually write is
 * `AuditEventType::as_str` in `server/src/models.rs`. Nothing connects them.
 *
 * Two things can go wrong, and only one of them is visible from the UI:
 *
 *   - An option naming a type the server never writes filters to nothing. The
 *     admin picks it, gets an empty table, and reasonably concludes the events
 *     did not happen.
 *   - A type the server writes with no matching option cannot be isolated at
 *     all. That is the state today, for fifty-seven of the seventy-five.
 *
 *     (The "sixty-six" this sentence used to read was already wrong when it was
 *     written: the two profile-config variants had landed without it being
 *     updated, so the real total was sixty-eight.
 *     `training_documentation_acknowledged` made sixty-nine and the six
 *     transactional-email types make seventy-five. Each arrived with a matching
 *     option, so the ratchet has stayed at fifty-seven throughout.)
 *
 *     `training_documentation_acknowledged` is deliberately filterable. It is
 *     the record issue #2 exists to produce, and a record that cannot be
 *     isolated in the audit log is not usable as one.
 *
 * The first is asserted as a hard rule: every offered option must exist on the
 * server. The second is asserted as a ratchet, because closing it is a product
 * decision rather than a bug fix -- but it may not silently get worse, and if
 * it gets better this test says so and asks to be updated.
 *
 * `process.cwd()` rather than `new URL(..., import.meta.url)` -- under jsdom
 * the global `URL` resolves relative references against the document base, not
 * the file URL. vitest pins cwd to `test.root`, which is the frontend
 * directory. See tests/structure/role-hierarchy.spec.ts.
 */
const FRONTEND_ROOT = process.cwd()
const read = (rel: string) => readFileSync(join(FRONTEND_ROOT, rel), 'utf8')

/** Every `"snake_case"` string literal inside `impl AuditEventType`'s as_str. */
function serverEventTypes(): string[] {
  const source = read('../server/src/models.rs')
  const start = source.indexOf('impl AuditEventType')
  expect(start, 'impl AuditEventType not found in server/src/models.rs').toBeGreaterThan(-1)

  // The impl block ends at the first line that is exactly `}` at column zero.
  const rest = source.slice(start)
  const end = rest.search(/\n\}\n/)
  expect(end, 'could not find the end of impl AuditEventType').toBeGreaterThan(-1)

  const body = rest.slice(0, end)
  const found = [...body.matchAll(/=> "([a-z_]+)"/g)]
    .map((m) => m[1])
    .filter((v): v is string => v !== undefined)
  // Anti-vacuity: a regex that matched nothing would make every assertion below
  // pass while checking nothing at all.
  expect(found.length, 'no event types parsed out of AuditEventType::as_str').toBeGreaterThan(20)
  return [...new Set(found)].sort()
}

/** Every non-empty `<option value="...">` in the filter select. */
function offeredEventTypes(): string[] {
  const source = read('src/components/AuditLogTable.vue')
  const template = source.slice(0, source.indexOf('</template>'))
  const found = [...template.matchAll(/<option value="([a-z_]+)"/g)]
    .map((m) => m[1])
    .filter((v): v is string => v !== undefined)
  expect(found.length, 'no filter options parsed out of AuditLogTable.vue').toBeGreaterThan(0)
  return [...new Set(found)].sort()
}

describe('the audit filter against the server enum', () => {
  it('offers nothing the server cannot write', () => {
    const server = new Set(serverEventTypes())
    const bogus = offeredEventTypes().filter((t) => !server.has(t))

    expect(
      bogus,
      'these filter options name event types no server code path writes, so ' +
        'choosing one shows an empty table that looks like an absence of events'
    ).toEqual([])
  })

  // A ratchet, not a target. Recorded so the gap cannot widen unnoticed and
  // cannot narrow without somebody updating this number on purpose.
  it('leaves exactly the recorded number of event types unfilterable', () => {
    const offered = new Set(offeredEventTypes())
    const missing = serverEventTypes().filter((t) => !offered.has(t))

    expect(
      missing.length,
      `the filterable set changed. ${missing.length} of ${serverEventTypes().length} ` +
        'server event types have no option. If that went down, lower the number ' +
        'here and say so; if it went up, an event type was added without a way ' +
        'to filter for it'
      // 57 -> 62: the Groups.io module added five event types
      // (mailing_list_subscribe / _unsubscribe / _sync_add / _sync_remove and
      // user_email_change). They join the unfiltered set deliberately -- the
      // filter offers a curated subset, and these are diagnostic rather than
      // access-control events.
      // 62 -> 69: the membership module added seven more (membership_granted /
      // _revoked / _payment_recorded / _last_admin_protected and
      // subscription_started / _canceled / _payment_failed). Same rationale --
      // billing lifecycle records, not access-control filters.
      // 69 -> 71: metered tool billing added tool_usage_charged and
      // tool_session_abandoned. Same rationale -- billing records, not filters.
      // 71 -> 74: first-class cards (#33) added four event types. Three are
      // card-management records (card_issued / card_disabled / card_released)
      // and join the unfiltered set deliberately, like the billing events.
      // The fourth, revoked_card_presented, is an access-control/fraud signal
      // and IS offered as a filter option -- so it does not count here.
      // 74 -> 76: training waivers (#36) added training_waiver_granted /
      // _revoked. Admin lifecycle records, like the card-management events --
      // unfiltered deliberately.
      // 76 -> 85: power topology (#42) added nine facility-mutation records
      // (power_circuit_created/_updated/_deleted, power_outlet_*, and
      // power_receptacle_*). Admin facility-config records, not access-control
      // filters -- unfiltered deliberately, like the door/place management set.
      // 85 -> 89: power interrupt (#44) added circuit_overage_shutoff,
      // emergency_lockout_engaged / _cleared, and firmware_selftrip_reported.
      // Safety-lifecycle records; unfiltered deliberately alongside the rest.
      // 89 -> 94: per-member rate tiers (#34) added tool_rate_tier_created /
      // _updated / _deleted and tool_tier_assigned / _unassigned. Billing-admin
      // records, not access-control filters -- unfiltered deliberately.
      // 94 -> 101: data-driven RBAC administration (#65) added role_created /
      // _updated / _deleted, role_permissions_changed, role_inheritance_changed,
      // and user_role_assigned / _unassigned. These are surfaced on the RBAC
      // admin screen itself; in the general audit filter they join the
      // unfiltered admin-lifecycle set, like the facility/billing records above.
      // 101 -> 105: tool module wiring (#83) added tool_module_created /
      // _deleted and tool_interlock_created / _deleted. Facility-configuration
      // records -- who bound a reader to a plug, who authored or removed a
      // safety interlock -- so they join the unfiltered set alongside the power
      // topology events. They are still recorded and readable; what they do not
      // get is a curated filter option.
      // 105 -> 105: the session sweep (#173) added tool_released_by_sweep, which
      // IS offered -- like revoked_card_presented, it is a signal that a device
      // is not doing its job, and a signal nobody can isolate in the log is not
      // loud. So it does not count here.
      // 105 -> 106: #182 added resource_updated -- an administrator changing a
      // resource-level attribute (the session profile). A facility-configuration
      // record like the binding events, so it joins the unfiltered set.
      // 106 -> 112: #225 added seven. oauth_signin is a sign-in and IS
      // offered; the other six -- oauth_client_created / _updated /
      // _secret_rotated / _deleted, oauth_consent_granted and
      // oauth_signing_key_rotated -- are app-administration records, like the
      // RBAC administration set, and join the unfiltered set deliberately.
      // 112 -> 114: #226 added member_notified and notification_kinds_declared.
      // Delivery records, like the mail and billing ones, and unfiltered
      // deliberately.
      // 114 -> 116: membership plans (#270) added membership_plan_changed and
      // membership_plan_assigned. Billing-administration records, like the
      // rate-tier set (#34), and unfiltered for the same reason.
      // 116 -> 118: dues overrides (#272) added membership_dues_override_set
      // and membership_dues_override_removed. Billing-administration records
      // again, and unfiltered for the same reason.
      // 118 -> 119: #273 added membership_price_unresolved, a Warning the
      // alert feed carries; unfiltered here like the other billing records.
      // 119 -> 122: #271 added membership_plan_roles_granted,
      // membership_plan_roles_removed and membership_plan_role_refused.
      // Billing records again, and unfiltered for the same reason.
      // 122 -> 126: the cutover's proposed role changes added
      // membership_role_change_proposed, membership_role_change_dismissed,
      // membership_proposals_digest and membership_automation_changed. Billing
      // records like the #271 set; a proposal and its outcome are listed in
      // full on the membership page, which is where they are looked for.
      // 126 -> 127: the onboarding launch (#299) added
      // membership_onboarding_launched -- once, by an administrator, with its
      // counts. A billing-administration record like the set above; who it
      // moved is on the membership page's waiting list.
    ).toBe(127)
  })

  // Named separately because these are the ones that matter in an
  // access-control system, and a change to the count above should not be able
  // to quietly leave them out.
  it('cannot filter for any door event', () => {
    const offered = new Set(offeredEventTypes())
    const doorEvents = serverEventTypes().filter((t) => t.startsWith('door_'))

    expect(doorEvents.length, 'no door_* events found on the server').toBeGreaterThan(4)
    expect(
      doorEvents.filter((t) => offered.has(t)),
      'a door event is now filterable -- good; update this test and the count above'
    ).toEqual([])
  })

  it('cannot filter for any MFA or device event either', () => {
    const offered = new Set(offeredEventTypes())
    const security = serverEventTypes().filter(
      (t) => t.startsWith('mfa_') || t.startsWith('device_')
    )

    expect(security.length).toBeGreaterThan(4)
    expect(security.filter((t) => offered.has(t))).toEqual([])
  })
})
