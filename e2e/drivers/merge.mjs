// Tier: merging one member record into another (#118), against the live stack.
//
// Two accounts become one. Every claim here is about rows that moved between
// users, and a source check cannot see rows: a merge that re-pointed the
// ledger but not the cards reads identically to one that did both.
//
//   * the preview names what will move and every warning, and changes nothing;
//   * the commit is refused (409) without the full set of acknowledged codes --
//     none, and a partial set, asserted separately;
//   * after the commit the absorbed id resolves nowhere (404, and its username
//     no longer signs in) while its email signs in AS THE SURVIVOR;
//   * the survivor's balance is the SUM of both ledgers, its role is the union,
//     the absorbed card and address are now the survivor's;
//   * attribution survives: an audit event written about the absorbed account
//     before the merge is attributed to the survivor after it;
//   * the survivor's old sessions are revoked (roles changed).
//
// run.sh follows with the database-side oracle: no absorbed id named in
// user_merges is still a user.

import {
  assertEq,
  main,
  ok,
  GET,
  POST,
  PUT,
  RUN_TAG,
  PASSWORD,
  account,
  adminAccount,
  login,
} from './lib.mjs'

const view = async (token) => (await GET('/api/membership', { token })).json?.data ?? {}

await main(async () => {
  const admin = await adminAccount('merge_admin')
  const survivor = await account('merge_survivor')
  const absorbed = await account('merge_absorbed')

  // ---- furnish both accounts --------------------------------------------------
  for (const who of [survivor, absorbed]) {
    const pay = await POST('/api/admin/membership/payments', {
      token: admin.token,
      body: { user_id: who.user.id, amount: '25.00', description: 'merge fixture' },
    })
    assertEq(`merge/fixture-payment/${who.username}`, 200, pay.status, pay.text.slice(0, 200))
  }
  // 25 in, one period of dues (10) out: 15 each, so the merged balance is 30.
  const survivorBefore = await view(survivor.token)
  assertEq('merge/fixture-survivor-balance', '15.00', survivorBefore.balance, JSON.stringify(survivorBefore))

  // #270: a membership plan travels with the dues clock it belongs to. Both
  // accounts are enrolled (on the default plan, at 10.00); the absorbed one is
  // then moved to a plan of its own, so the two disagree about the plan.
  const DEFAULT_PLAN = 'CSS E2E Membership' // [membership].plan_name in the stack config
  const planName = `Merge plan ${RUN_TAG}`
  const madePlan = await POST('/api/admin/membership/plans', {
    token: admin.token,
    body: { name: planName, due_amount: '4.00', due_period: 'monthly', lapsed_role: 'historical' },
  })
  assertEq('merge/fixture-plan-created', 200, madePlan.status, madePlan.text.slice(0, 200))
  const planId = madePlan.json?.data?.id
  const onPlan = (id) => PUT(`/api/admin/membership/users/${id}/plan`, { token: admin.token, body: { plan_id: planId } })
  assertEq('merge/fixture-absorbed-on-the-plan', 200, (await onPlan(absorbed.user.id)).status)
  assertEq('merge/fixture-absorbed-sees-the-plan', planName, (await view(absorbed.token)).plan_name)

  // #272: each account has a dues override of its own. A member has one live
  // override, so the merge must choose, and say that it did.
  const override = (id, body) => PUT(`/api/admin/membership/users/${id}/dues-override`, { token: admin.token, body })
  const duesOf = async (id) => (await GET(`/api/admin/membership/users/${id}/dues-override`, { token: admin.token })).json?.data ?? {}
  assertEq('merge/fixture-survivor-override', 200, (await override(survivor.user.id, { kind: 'amount', amount: '9.00', reason: 'merge fixture, survivor' })).status)
  assertEq('merge/fixture-absorbed-override', 200, (await override(absorbed.user.id, { kind: 'exempt', reason: 'merge fixture, absorbed' })).status)

  const staff = await PUT(`/api/admin/users/${absorbed.user.id}/role`, { token: admin.token, body: { role: 'staff' } })
  assertEq('merge/fixture-absorbed-is-staff', 200, staff.status, staff.text.slice(0, 200))

  const cardCode = `MERGE${RUN_TAG}`.slice(0, 16)
  const card = await POST(`/api/cards/user/${absorbed.user.id}`, { token: admin.token, body: { code: cardCode } })
  assertEq('merge/fixture-card-issued', 200, card.status, card.text.slice(0, 200))
  const cardId = card.json?.data?.id

  const extra = `extra.${RUN_TAG}@e2e.invalid`
  const added = await POST(`/api/users/${absorbed.user.id}/emails`, { token: admin.token, body: { email: extra } })
  assertEq('merge/fixture-secondary-added', 200, added.status, added.text.slice(0, 200))

  // ---- the duplicates report (#38): the pair is there before, gone after ----------
  // Two accounts with the same name whose addresses differ only by dots: the
  // ToolPass-vs-Stripe shape. Registered directly so the full name is ours.
  const dupName = `Dup Person ${RUN_TAG}`
  const dupReg = async (username, email) =>
    POST('/api/auth/register', { body: { username, email, password: PASSWORD, full_name: dupName } })
  const dupA = await dupReg(`e2e_dupa_${RUN_TAG}`, `d.u.p.${RUN_TAG}@e2e.invalid`)
  const dupB = await dupReg(`e2e_dupb_${RUN_TAG}`, `dup${RUN_TAG}@e2e.invalid`)
  ok('merge/dup-fixture-registered', [dupA.status, dupB.status].every((c) => c === 200 || c === 201), `${dupA.status}/${dupB.status}`)
  // Registration answers with the user itself, not a login envelope.
  const dupAId = dupA.json?.data?.id
  const dupBId = dupB.json?.data?.id
  const report = await GET('/api/admin/users/duplicates', { token: admin.token })
  assertEq('merge/duplicates-report-ok', 200, report.status, report.text.slice(0, 200))
  const pair = (report.json?.data ?? []).find((c) => c.a.id === dupAId && c.b.id === dupBId)
  ok('merge/duplicates-report-finds-the-pair', !!pair, `pairs: ${JSON.stringify((report.json?.data ?? []).map((c) => [c.a.username, c.b.username]))}`)
  ok('merge/duplicates-report-gives-both-reasons', pair?.reasons?.includes('same_name') && pair?.reasons?.includes('email_alias'), JSON.stringify(pair?.reasons))
  // Not for a non-admin.
  const reportPeer = await GET('/api/admin/users/duplicates', { token: survivor.token })
  assertEq('merge/duplicates-report-is-admin-only', 403, reportPeer.status)
  // #270: only the absorbed account of this pair is enrolled, and it is on
  // the plan. The survivor adopts its renewal date -- and so must adopt the
  // plan that date belongs to, or it would be charged the default's dues on
  // a clock that was paid for at the plan's.
  assertEq('merge/dup-fixture-absorbed-on-the-plan', 200, (await onPlan(dupBId)).status)
  const dupPay = await POST('/api/admin/membership/payments', {
    token: admin.token,
    body: { user_id: dupBId, amount: '4.00', description: 'merge fixture, plan dues' },
  })
  assertEq('merge/dup-fixture-absorbed-enrolled', 200, dupPay.status, dupPay.text.slice(0, 200))
  // Merge the pair through the same preview/ack path, then it must be gone.
  const dupPreview = await POST(`/api/admin/users/${dupAId}/merge/preview`, { token: admin.token, body: { absorbed_id: dupBId } })
  const dupCodes = (dupPreview.json?.data?.warnings ?? []).map((w) => w.code)
  const dupMerge = await POST(`/api/admin/users/${dupAId}/merge`, { token: admin.token, body: { absorbed_id: dupBId, acknowledged: dupCodes } })
  assertEq('merge/dup-pair-merged', 200, dupMerge.status, dupMerge.text.slice(0, 200))
  ok('merge/dup-preview-says-the-clock-is-adopted', dupCodes.includes('next_due_adopted'), `warnings: ${dupCodes.join(', ')}`)
  ok('merge/dup-preview-has-no-plan-conflict', !dupCodes.includes('plan_mismatch'), `warnings: ${dupCodes.join(', ')}`)
  const dupSurvivor = await login(`e2e_dupa_${RUN_TAG}`)
  const dupView = await view(dupSurvivor.json?.data?.token)
  ok('merge/adopted-clock-is-running', dupView.enrolled === true, JSON.stringify(dupView))
  assertEq('merge/adopted-clock-brings-its-plan', planName, dupView.plan_name, JSON.stringify(dupView))
  const reportAfter = await GET('/api/admin/users/duplicates', { token: admin.token })
  ok(
    'merge/duplicates-report-pair-gone-after-merge',
    !(reportAfter.json?.data ?? []).some((c) => c.a.id === dupBId || c.b.id === dupBId),
    'the absorbed account still appears in the duplicates report'
  )

  // ---- the preview --------------------------------------------------------------
  const previewPath = `/api/admin/users/${survivor.user.id}/merge/preview`
  const mergePath = `/api/admin/users/${survivor.user.id}/merge`

  const preview = await POST(previewPath, { token: admin.token, body: { absorbed_id: absorbed.user.id } })
  assertEq('merge/preview-accepted', 200, preview.status, preview.text.slice(0, 300))
  const plan = preview.json?.data ?? {}
  const codes = (plan.warnings ?? []).map((w) => w.code)
  ok('merge/preview-names-the-parties', plan.survivor?.id === survivor.user.id && plan.absorbed?.id === absorbed.user.id, JSON.stringify(plan))
  ok('merge/preview-warns-login-lost', codes.includes('absorbed_login_lost'), `warnings: ${codes.join(', ')}`)
  ok('merge/preview-warns-roles-raise-level', codes.includes('roles_raise_level'), `warnings: ${codes.join(', ')}`)
  ok(
    'merge/preview-warns-absorbed-logged-in-more-recently',
    codes.includes('absorbed_logged_in_more_recently'),
    `the absorbed account signed in after the survivor; warnings: ${codes.join(', ')}`
  )
  ok('merge/preview-warns-the-plans-differ', codes.includes('plan_mismatch'), `warnings: ${codes.join(', ')}`)
  ok('merge/preview-warns-both-have-a-dues-override', codes.includes('dues_override_conflict'), `warnings: ${codes.join(', ')}`)
  assertEq('merge/preview-counts-the-dues-override', 1, plan.moves?.['membership_dues_overrides.user_id'], JSON.stringify(plan.moves))
  ok('merge/preview-counts-the-ledger', (plan.moves?.['membership_ledger.user_id'] ?? 0) >= 2, JSON.stringify(plan.moves))
  assertEq('merge/preview-counts-the-card', 1, plan.moves?.['user_cards.user_id'], JSON.stringify(plan.moves))
  assertEq('merge/preview-counts-both-addresses', 2, plan.moves?.['user_emails.user_id'], JSON.stringify(plan.moves))
  assertEq('merge/preview-counts-the-new-role', 1, plan.moves?.['user_roles.user_id'], JSON.stringify(plan.moves))

  // A preview changes nothing: the absorbed account is intact afterwards.
  const stillThere = await GET(`/api/users/${absorbed.user.id}`, { token: admin.token })
  assertEq('merge/preview-changes-nothing', 200, stillThere.status)

  // ---- refusals -----------------------------------------------------------------
  const self = await POST(previewPath, { token: admin.token, body: { absorbed_id: survivor.user.id } })
  assertEq('merge/self-merge-refused', 400, self.status)
  const own = await POST(`/api/admin/users/${admin.user.id}/merge/preview`, { token: admin.token, body: { absorbed_id: absorbed.user.id } })
  assertEq('merge/own-account-refused', 400, own.status)
  const peer = await POST(previewPath, { token: survivor.token, body: { absorbed_id: absorbed.user.id } })
  assertEq('merge/non-admin-refused', 403, peer.status)

  const noAck = await POST(mergePath, { token: admin.token, body: { absorbed_id: absorbed.user.id } })
  assertEq('merge/commit-without-acknowledgement-refused', 409, noAck.status, noAck.text.slice(0, 200))
  const partial = await POST(mergePath, { token: admin.token, body: { absorbed_id: absorbed.user.id, acknowledged: codes.slice(0, 1) } })
  assertEq('merge/commit-with-partial-acknowledgement-refused', 409, partial.status, partial.text.slice(0, 200))
  // Refusals change nothing either.
  const stillThere2 = await GET(`/api/users/${absorbed.user.id}`, { token: admin.token })
  assertEq('merge/refusals-change-nothing', 200, stillThere2.status)

  // ---- the commit ---------------------------------------------------------------
  const commit = await POST(mergePath, { token: admin.token, body: { absorbed_id: absorbed.user.id, acknowledged: codes } })
  assertEq('merge/commit-accepted', 200, commit.status, commit.text.slice(0, 300))
  const outcome = commit.json?.data ?? {}
  ok('merge/outcome-has-a-ledger-id', typeof outcome.merge_id === 'string', JSON.stringify(outcome))
  assertEq('merge/outcome-moved-the-card', 1, outcome.moved?.['user_cards.user_id'], JSON.stringify(outcome.moved))

  // ---- the absorbed identity is gone ----------------------------------------------
  const gone = await GET(`/api/users/${absorbed.user.id}`, { token: admin.token })
  assertEq('merge/absorbed-id-resolves-nowhere', 404, gone.status)
  const oldLogin = await login(absorbed.username)
  assertEq('merge/absorbed-username-no-longer-signs-in', 401, oldLogin.status)
  const viaEmail = await login(absorbed.email)
  assertEq('merge/absorbed-email-still-signs-in', 200, viaEmail.status, viaEmail.text.slice(0, 200))
  ok('merge/absorbed-email-signs-in-as-the-survivor', viaEmail.json?.data?.user?.id === survivor.user.id, `signed in as ${viaEmail.json?.data?.user?.id}`)
  const again = await POST(mergePath, { token: admin.token, body: { absorbed_id: absorbed.user.id, acknowledged: codes } })
  assertEq('merge/second-merge-of-the-same-account-is-404', 404, again.status)

  // ---- the survivor holds everything ------------------------------------------------
  // The survivor's roles changed, so its pre-merge session is revoked.
  const stale = await GET('/api/auth/me', { token: survivor.token })
  assertEq('merge/survivor-old-session-revoked', 401, stale.status)
  const fresh = await login(survivor.username)
  assertEq('merge/survivor-signs-in-again', 200, fresh.status)
  const token = fresh.json?.data?.token
  assertEq('merge/survivor-role-is-the-union', 'staff', fresh.json?.data?.user?.role, JSON.stringify(fresh.json?.data?.user))

  const balance = await view(token)
  assertEq('merge/survivor-balance-is-the-sum', '30.00', balance.balance, JSON.stringify(balance))
  // #270: both were enrolled, so the survivor keeps its own clock and its own plan.
  assertEq('merge/survivor-keeps-its-own-plan', DEFAULT_PLAN, balance.plan_name, JSON.stringify(balance))
  // #272: the survivor's override stands; the absorbed account's exemption
  // arrives as history, revoked, and exempts nobody.
  const mergedDues = await duesOf(survivor.user.id)
  assertEq('merge/survivor-keeps-its-own-dues-override', 'amount', mergedDues.in_force?.kind, JSON.stringify(mergedDues))
  assertEq('merge/survivor-still-owes-its-override', '9.00', mergedDues.due_amount, JSON.stringify(mergedDues))
  assertEq('merge/survivor-is-not-made-exempt', false, mergedDues.exempt, JSON.stringify(mergedDues))
  assertEq('merge/both-overrides-are-on-the-record', 2, (mergedDues.history ?? []).length, JSON.stringify(mergedDues))
  ok('merge/absorbed-exemption-arrives-revoked', (mergedDues.history ?? []).some((o) => o.kind === 'exempt' && o.revoked_at), JSON.stringify(mergedDues))
  const ledger = await GET(`/api/admin/membership/users/${survivor.user.id}/ledger`, { token: admin.token })
  assertEq('merge/survivor-ledger-has-both-histories', 4, (ledger.json?.data ?? []).length, `entries: ${(ledger.json?.data ?? []).length}`)

  const emails = await GET(`/api/users/${survivor.user.id}/emails`, { token })
  const rows = emails.json?.data ?? []
  const movedPrimary = rows.find((r) => r.email === absorbed.email)
  const movedExtra = rows.find((r) => r.email === extra)
  ok('merge/absorbed-address-is-now-a-secondary', movedPrimary && movedPrimary.is_primary === false, JSON.stringify(rows))
  ok('merge/absorbed-secondary-came-along', !!movedExtra, JSON.stringify(rows))
  ok('merge/survivor-keeps-its-primary', rows.find((r) => r.is_primary)?.email === survivor.email, JSON.stringify(rows))

  const cards = await GET(`/api/cards/user/${survivor.user.id}`, { token: admin.token })
  ok('merge/absorbed-card-is-now-the-survivors', (cards.json?.data ?? []).some((c) => c.id === cardId), JSON.stringify(cards.json?.data))

  // ---- attribution survives -----------------------------------------------------------
  // The address-added event was written about the absorbed account before the
  // merge; it must now be attributed to the survivor rather than to nobody.
  const addedEvents = await GET('/api/admin/audit-logs?event_type=user_email_added&per_page=100', { token: admin.token })
  const mine = (addedEvents.json?.data ?? []).find((e) => e.event_data?.address === extra)
  ok('merge/audit-attribution-moves-to-the-survivor', mine?.user_id === survivor.user.id, `event: ${JSON.stringify(mine)}`)
  const mergedEvents = await GET('/api/admin/audit-logs?event_type=user_merged&per_page=100', { token: admin.token })
  const mergedEvent = (mergedEvents.json?.data ?? []).find((e) => e.event_data?.absorbed_id === absorbed.user.id)
  ok('merge/audit-records-the-merge', mergedEvent?.user_id === survivor.user.id && mergedEvent?.actor_id === admin.user.id, JSON.stringify(mergedEvent))
})
