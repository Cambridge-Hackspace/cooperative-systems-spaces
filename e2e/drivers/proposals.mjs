// Tier: proposed role changes (cutover todo 4), against the running server.
//
// The membership module's own role changes are put to a rule per kind:
// automatic (as before), shadow (held as a proposal for an administrator), or
// off. This driver sets the rule cal chose for the cutover -- grants
// automatic, removals held -- and proves, each with the role AND the
// proposal list as oracles:
//
//   * a lapse under shadow changes no role and records one proposal, which
//     names the change and why, and no membership_revoked record;
//   * a change wanted again is not proposed twice (a plan role is re-judged
//     every cycle);
//   * Apply makes exactly that change, audited with the proposal, once;
//   * Dismiss leaves it unmade, and it is not proposed again until the
//     module has once found it unwanted, after which it can be;
//   * paying again supersedes a held lapse;
//   * a proposal the person has moved on from is not applied, and is closed;
//   * off holds nothing and records nothing; shadow holds grants too;
//   * an administrator's own change of plan is never held;
//   * the daily digest carries counts and no names, and is sent once a day;
//   * the modes read back what was set, refuse what is not a mode, and are
//     audited.
//
// WHAT THIS DOES NOT PROVE: rules scoped to a role or a person (todo 5), or
// that the digest reaches Discord -- it is an ordinary notice in the
// membership category, and class webhooks are proven by the alerts stage.
//
// The modes are site-wide, and other drivers' members are still in the
// database, so every list read here is filtered to this run's people, and the
// modes are put back to automatic at the end whatever happened.

import { main, ok, assertEq, GET, POST, PUT, account, adminAccount } from './lib.mjs'

const DUES = '10.00' // [membership] due_amount in e2e/stack-config.toml
const PAST = '2000-01-01T00:00:00Z'

await main(async () => {
  const admin = await adminAccount('proposals_admin')
  const t = admin.token
  const tag = admin.username

  const setModes = (grant, removal) =>
    PUT('/api/admin/membership/automation', { token: t, body: { scope: 'everyone', grant, removal } })
  const reconcile = () => POST('/api/admin/membership/reconcile', { token: t })
  const cash = (u, amount = DUES) =>
    POST('/api/admin/membership/payments', { token: t, body: { user_id: u.user.id, amount, entry_type: 'cash_payment' } })
  const lapse = async (u) => {
    await POST(`/api/admin/membership/users/${u.user.id}/next-due`, { token: t, body: { next_due_at: PAST } })
  }
  const roleOf = async (u) => (await GET(`/api/users/${u.user.id}`, { token: u.token })).json?.data?.role
  const enrolled = async (u) => (await GET('/api/membership', { token: u.token })).json?.data?.enrolled
  const list = async (status = 'open') =>
    (await GET(`/api/admin/membership/proposals?status=${status}`, { token: t })).json?.data ?? []
  const of = async (u, status = 'open') => (await list(status)).filter((p) => p.user_id === u.user.id)
  const apply = (p) => POST(`/api/admin/membership/proposals/${p.id}/apply`, { token: t })
  const dismiss = (p) => POST(`/api/admin/membership/proposals/${p.id}/dismiss`, { token: t })
  const audits = async (type) =>
    (await GET(`/api/admin/audit-logs?event_type=${type}&per_page=100`, { token: t })).json?.data ?? []
  const auditsFor = async (type, u) => (await audits(type)).filter((a) => a.user_id === u.user.id)
  const heldRoles = async (u) => (await GET(`/api/admin/users/${u.user.id}/roles`, { token: t })).json?.data ?? []
  const holding = async (u, name) => (await heldRoles(u)).find((r) => r.name === name) ?? null
  const brief = (x) => JSON.stringify(x).slice(0, 400)

  try {
    // ---- the modes -----------------------------------------------------------
    const initial = (await GET('/api/admin/membership/automation', { token: t })).json?.data?.everyone
    assertEq('proposals/modes-start-automatic', JSON.stringify({ grant: 'automatic', removal: 'automatic' }), JSON.stringify(initial))
    const set = await setModes('automatic', 'shadow')
    assertEq('proposals/modes-set', 200, set.status, set.text.slice(0, 200))
    const read = (await GET('/api/admin/membership/automation', { token: t })).json?.data?.everyone
    assertEq('proposals/modes-read-back', JSON.stringify({ grant: 'automatic', removal: 'shadow' }), JSON.stringify(read))
    assertEq('proposals/a-mode-that-is-not-one-is-refused', 400, (await setModes('proposed', 'shadow')).status)
    assertEq('proposals/a-missing-kind-is-refused', 422, (await PUT('/api/admin/membership/automation', { token: t, body: { scope: 'everyone', grant: 'off' } })).status)
    const unchanged = (await GET('/api/admin/membership/automation', { token: t })).json?.data?.everyone
    assertEq('proposals/refusals-changed-nothing', JSON.stringify(read), JSON.stringify(unchanged))
    ok('proposals/mode-changes-are-audited', (await audits('membership_automation_changed')).some((a) => a.actor_id === admin.user.id && a.event_data?.to?.removal === 'shadow'), 'no membership_automation_changed record of this change')

    // ---- a lapse is held ------------------------------------------------------
    const lena = await account('prop_lena')
    await cash(lena)
    ok('proposals/grants-are-still-automatic', (await roleOf(lena)) === 'active', `role ${await roleOf(lena)}`)
    await lapse(lena)
    const run = await reconcile()
    ok('proposals/reconcile-ok', run.json?.data?.ok === true, run.text.slice(0, 200))
    // Precondition first: the lapse happened, so a kept role is the hold.
    ok('proposals/the-lapse-happened', (await enrolled(lena)) === false)
    ok('proposals/a-held-lapse-changes-no-role', (await roleOf(lena)) === 'active', `role ${await roleOf(lena)}`)
    ok('proposals/and-records-no-revocation', (await auditsFor('membership_revoked', lena)).length === 0, brief(await auditsFor('membership_revoked', lena)))
    const lenaOpen = await of(lena)
    assertEq('proposals/one-proposal-for-the-lapse', 1, lenaOpen.length, brief(lenaOpen))
    const lp = lenaOpen[0] ?? {}
    ok('proposals/it-names-the-change-and-why',
      lp.change === 'tier' && lp.kind === 'removal' && lp.from_role === 'active' && lp.to_role === 'historical' && lp.reason === 'dues are not covered',
      brief(lp))
    ok('proposals/it-names-the-person', lp.user_name !== undefined && lp.user_email === lena.email, brief(lp))
    ok('proposals/proposing-is-recorded', (await auditsFor('membership_role_change_proposed', lena)).some((a) => a.event_data?.proposal_id === lp.id), 'no proposed record')

    // The digest went with that cycle: counts, no names, open as listed.
    const openNow = (await list()).length
    const digests = await audits('membership_proposals_digest')
    assertEq('proposals/one-digest', 1, digests.length, brief(digests))
    const d = digests[0] ?? {}
    assertEq('proposals/the-digest-counts-what-is-open', openNow, d.event_data?.open, brief(d))
    ok('proposals/the-digest-counts-what-was-proposed', d.event_data?.proposed >= 1, brief(d))
    assertEq('proposals/the-digest-carries-counts-only', JSON.stringify(['applied', 'dismissed', 'onboarding_waiting', 'open', 'proposed', 'since']), JSON.stringify(Object.keys(d.event_data ?? {}).sort()), brief(d))
    ok('proposals/the-digest-names-nobody', d.user_id === null && !JSON.stringify(d).includes(lena.email), brief(d))

    // ---- a plan role is re-judged every cycle, and proposed once --------------
    const mkRole = async (name) =>
      (await POST('/api/admin/rbac/roles', { token: t, body: { name, description: 'e2e proposals extra role', level: 0 } })).json?.data?.id
    const extraName = `propx_${tag}`
    const extra = await mkRole(extraName)
    const plan = (await POST('/api/admin/membership/plans', {
      token: t,
      body: { name: `Proposals ${tag}`, due_amount: '3.00', due_period: 'monthly', member_role: 'active', lapsed_role: 'historical' },
    })).json?.data ?? {}
    await PUT(`/api/admin/membership/plans/${plan.id}/roles`, { token: t, body: { roles: [extraName] } })
    ok('proposals/fixture-plan', typeof extra === 'string' && typeof plan.id === 'string', brief(plan))
    const setPlan = (u, planId) => PUT(`/api/admin/membership/users/${u.user.id}/plan`, { token: t, body: { plan_id: planId } })

    const pia = await account('prop_pia')
    await setPlan(pia, plan.id)
    await cash(pia, '3.00')
    ok('proposals/pia-holds-the-plan-role', (await holding(pia, extraName))?.by_plan === true)
    await lapse(pia)
    await reconcile()
    ok('proposals/pia-keeps-the-plan-role-while-held', (await holding(pia, extraName))?.by_plan === true, brief(await heldRoles(pia)))
    const piaFirst = await of(pia)
    const piaRole = piaFirst.filter((p) => p.change === 'plan_role')
    assertEq('proposals/pia-has-a-tier-and-a-plan-role-proposal', 2, piaFirst.length, brief(piaFirst))
    ok('proposals/the-plan-role-proposal-names-the-role', piaRole[0]?.kind === 'removal' && piaRole[0]?.from_role === extraName && piaRole[0]?.reason === 'they are not enrolled', brief(piaRole))
    await reconcile()
    const piaAgain = (await of(pia)).filter((p) => p.change === 'plan_role')
    assertEq('proposals/wanted-again-is-not-proposed-twice', 1, piaAgain.length, brief(piaAgain))
    ok('proposals/wanted-again-is-the-same-proposal-seen-later',
      piaAgain[0]?.id === piaRole[0]?.id && piaAgain[0]?.first_seen_at === piaRole[0]?.first_seen_at && piaAgain[0]?.last_seen_at > piaRole[0]?.last_seen_at,
      `${brief(piaRole)} then ${brief(piaAgain)}`)

    // ---- Apply ----------------------------------------------------------------
    const applied = await apply(lp)
    assertEq('proposals/apply-accepted', 200, applied.status, applied.text.slice(0, 200))
    assertEq('proposals/apply-makes-the-change', 'historical', await roleOf(lena))
    ok('proposals/applied-leaves-the-open-list', (await of(lena)).length === 0, brief(await of(lena)))
    ok('proposals/applied-is-listed-as-applied', (await of(lena, 'applied')).some((p) => p.id === lp.id), brief(await of(lena, 'applied')))
    const revoked = await auditsFor('membership_revoked', lena)
    ok('proposals/apply-is-audited-as-the-change-with-who-and-which',
      revoked.length === 1 && revoked[0]?.actor_id === admin.user.id && revoked[0]?.event_data?.proposal_id === lp.id && revoked[0]?.event_data?.to === 'historical',
      brief(revoked))
    assertEq('proposals/applying-twice-is-refused', 409, (await apply(lp)).status)
    assertEq('proposals/and-dismissing-an-applied-one', 409, (await dismiss(lp)).status)

    // ---- Dismiss, and when a dismissal stops holding ---------------------------
    const piaDismissed = await dismiss(piaRole[0] ?? {})
    assertEq('proposals/dismiss-accepted', 200, piaDismissed.status, piaDismissed.text.slice(0, 200))
    ok('proposals/dismiss-leaves-the-role', (await holding(pia, extraName))?.by_plan === true)
    ok('proposals/dismissing-is-recorded', (await auditsFor('membership_role_change_dismissed', pia)).some((a) => a.actor_id === admin.user.id), 'no dismissed record')
    await reconcile()
    ok('proposals/a-dismissed-change-is-not-proposed-again', (await of(pia)).every((p) => p.change !== 'plan_role'), brief(await of(pia)))
    // She pays again: the role is wanted, so the dismissal no longer holds,
    // and her held tier lapse is superseded. A second lapse is proposed anew.
    await cash(pia, '3.00')
    ok('proposals/paying-again-supersedes-the-held-lapse', (await of(pia)).length === 0 && (await of(pia, 'superseded')).some((p) => p.change === 'tier'), brief(await of(pia, 'superseded')))
    await lapse(pia)
    await reconcile()
    const piaThird = (await of(pia)).filter((p) => p.change === 'plan_role')
    ok('proposals/after-it-was-wanted-it-can-be-proposed-again', piaThird.length === 1 && piaThird[0]?.id !== piaRole[0]?.id, brief(piaThird))

    // ---- a proposal the person moved on from ----------------------------------
    const sam = await account('prop_sam')
    await cash(sam)
    await lapse(sam)
    await reconcile()
    const sp = (await of(sam))[0] ?? {}
    ok('proposals/sam-lapse-held', sp.kind === 'removal' && (await roleOf(sam)) === 'active', brief(sp))
    await PUT(`/api/admin/users/${sam.user.id}/role`, { token: t, body: { role: 'staff' } })
    const stale = await apply(sp)
    assertEq('proposals/a-moved-on-proposal-is-not-applied', 409, stale.status, stale.text.slice(0, 200))
    ok('proposals/the-refusal-says-why', /no longer fits/.test(stale.text) && /staff/.test(stale.text), stale.text.slice(0, 200))
    assertEq('proposals/and-the-role-stands', 'staff', await roleOf(sam))
    ok('proposals/and-it-is-closed', (await of(sam)).length === 0 && (await of(sam, 'superseded')).some((p) => p.id === sp.id), brief(await of(sam, 'superseded')))

    // ---- a merge of two people with the same change held ----------------------
    // Both lapsed, so each has an open tier proposal: the one-open-per-change
    // index would refuse the absorbed one's move. Its open proposal describes
    // an account that is ending, so it is closed, then moved as history.
    const mia = await account('prop_mia')
    const max = await account('prop_max')
    for (const u of [mia, max]) {
      await cash(u)
      await lapse(u)
    }
    await reconcile()
    const miaOpen = (await of(mia))[0] ?? {}
    const maxOpen = (await of(max))[0] ?? {}
    ok('proposals/merge-fixture-both-held', miaOpen.change === 'tier' && maxOpen.change === 'tier', `${brief(miaOpen)} ${brief(maxOpen)}`)
    const mergePath = `/api/admin/users/${mia.user.id}/merge`
    const preview = await POST(`${mergePath}/preview`, { token: t, body: { absorbed_id: max.user.id } })
    const codes = (preview.json?.data?.warnings ?? []).map((w) => w.code)
    const merged = await POST(mergePath, { token: t, body: { absorbed_id: max.user.id, acknowledged: codes } })
    assertEq('proposals/a-merge-with-both-held-succeeds', 200, merged.status, merged.text.slice(0, 300))
    const miaAfter = await of(mia)
    ok('proposals/the-survivor-keeps-its-own-open-proposal', miaAfter.length === 1 && miaAfter[0]?.id === miaOpen.id, brief(miaAfter))
    ok('proposals/the-absorbed-one-moves-closed', (await of(mia, 'superseded')).some((p) => p.id === maxOpen.id), brief(await of(mia, 'superseded')))

    // ---- an administrator's own change of plan is never held ------------------
    const alma = await account('prop_alma')
    await setPlan(alma, plan.id)
    await cash(alma, '3.00')
    ok('proposals/alma-holds-the-plan-role', (await holding(alma, extraName))?.by_plan === true)
    await setPlan(alma, null)
    ok('proposals/an-admin-plan-change-takes-the-role-at-once', (await holding(alma, extraName)) === null, brief(await heldRoles(alma)))
    ok('proposals/and-proposes-nothing', (await of(alma)).length === 0, brief(await of(alma)))

    // ---- off ------------------------------------------------------------------
    await setModes('automatic', 'off')
    const otto = await account('prop_otto')
    await cash(otto)
    await lapse(otto)
    await reconcile()
    ok('proposals/off-lapses-the-membership', (await enrolled(otto)) === false)
    ok('proposals/off-changes-no-role', (await roleOf(otto)) === 'active', `role ${await roleOf(otto)}`)
    ok('proposals/off-records-nothing', (await of(otto)).length === 0 && (await auditsFor('membership_role_change_proposed', otto)).length === 0, brief(await of(otto)))

    // ---- shadow holds grants too ----------------------------------------------
    await setModes('shadow', 'shadow')
    const gail = await account('prop_gail')
    const before = await roleOf(gail)
    await cash(gail)
    ok('proposals/a-held-grant-enrolls', (await enrolled(gail)) === true)
    assertEq('proposals/a-held-grant-changes-no-role', before, await roleOf(gail))
    const gp = (await of(gail))[0] ?? {}
    ok('proposals/the-grant-is-proposed', gp.kind === 'grant' && gp.to_role === 'active' && gp.from_role === before && gp.reason === 'dues are paid', brief(gp))
    assertEq('proposals/applying-a-grant', 200, (await apply(gp)).status)
    assertEq('proposals/applying-a-grant-grants', 'active', await roleOf(gail))
    ok('proposals/the-grant-is-audited-with-the-proposal', (await auditsFor('membership_granted', gail)).some((a) => a.event_data?.proposal_id === gp.id && a.actor_id === admin.user.id), brief(await auditsFor('membership_granted', gail)))

    // ---- the digest is daily ----------------------------------------------------
    await reconcile()
    assertEq('proposals/the-digest-is-sent-once-a-day', 1, (await audits('membership_proposals_digest')).length)
  } finally {
    const back = await setModes('automatic', 'automatic')
    assertEq('proposals/modes-put-back', 200, back.status, back.text.slice(0, 200))
  }
})
