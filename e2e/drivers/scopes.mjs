// Cutover todo 5: role automation decided by how a member arrived.
//
// Two ways in. A member who signs up through CS:S checkout is linked by the
// checkout webhook; the space's existing Stripe subscribers are linked by the
// stripe-link import. Rules are set for everyone, for each of those two, and
// for one person, and the most specific one decides.
//
// Phases, because the import is a separate binary that run.sh runs between
// them:
//
//   setup  register three people and give each a subscription in the fake
//          Stripe, so the real `stripe-link --commit` that follows links them
//          as imported (ivo, ida, pat). Records who they are.
//   main   link a checkout member through the signed webhook, then the cases.
//
// Every rule this driver sets is put back in `finally`.

import { createHmac } from 'node:crypto'
import { readFileSync, writeFileSync } from 'node:fs'

import { main, ok, assertEq, GET, POST, PUT, RUN_TAG, account, adminAccount, login, tokenOf } from './lib.mjs'

const SINK = process.env.CSS_STRIPE_SINK_URL ?? 'http://127.0.0.1:4391'
const DIR = process.env.CSS_STACK_DIR ?? '/stack'
const STATE = `${DIR}/scopes-state.json`
const phase = process.argv[2] ?? 'main'
// MUST match e2e/stack-config.toml: [stripe] webhook secret, [membership] dues.
const WEBHOOK_SECRET = 'e2e-stripe-webhook-secret'
const DUES = '10.00'
const DUES_CENTS = 1000
const PAST = '2000-01-01T00:00:00Z'
const IMPORTED = ['ivo', 'ida', 'pat']

async function sink(path, body) {
  const r = await fetch(`${SINK}${path}`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(body),
  })
  if (!r.ok) throw new Error(`sink ${path} -> ${r.status}`)
}

function webhook(type, object) {
  const event = { type, data: { object } }
  const raw = JSON.stringify(event)
  const t = Math.floor(Date.now() / 1000)
  const v1 = createHmac('sha256', WEBHOOK_SECRET).update(`${t}.${raw}`).digest('hex')
  return POST('/api/stripe/webhook', { body: event, headers: { 'Stripe-Signature': `t=${t},v1=${v1}` } })
}

await main(async () => {
  if (phase === 'setup') {
    // Only these three in the fake Stripe's list, so the import links
    // nobody else. The stripe-link cases before this have finished with it.
    await sink('/_control/reset', {})
    const people = {}
    for (const k of IMPORTED) {
      const u = await account(`scope_${k}`)
      people[k] = { username: u.username, id: u.user.id }
      await sink('/_control/subscription', {
        id: `sub_scope_${k}_${u.user.id}`,
        status: 'active',
        customer: { id: `cus_scope_${k}_${u.user.id}`, object: 'customer', email: u.email, name: null },
        price: 'price_legacy_scope',
        unit_amount: 7500,
      })
    }
    writeFileSync(STATE, JSON.stringify(people))
    ok('scopes/setup-subscriptions-placed', true)
    return
  }

  const st = JSON.parse(readFileSync(STATE, 'utf8'))
  const relogin = async (k) => {
    const li = await login(st[k].username)
    if (li.status !== 200) throw new Error(`login ${st[k].username} -> ${li.status}`)
    return { username: st[k].username, token: tokenOf(li), user: li.json.data.user }
  }
  const [ivo, ida, pat] = await Promise.all(IMPORTED.map(relogin))

  const admin = await adminAccount('scopes_admin')
  const t = admin.token
  const brief = (x) => JSON.stringify(x).slice(0, 400)
  const automation = async () => (await GET('/api/admin/membership/automation', { token: t })).json?.data
  const setScope = (scope, grant, removal) =>
    PUT('/api/admin/membership/automation', { token: t, body: { scope, grant, removal } })
  const person = async (u) => (await GET(`/api/admin/membership/users/${u.user.id}/automation`, { token: t })).json?.data
  const setPerson = (u, grant, removal) =>
    PUT(`/api/admin/membership/users/${u.user.id}/automation`, { token: t, body: { grant, removal } })
  const reconcile = () => POST('/api/admin/membership/reconcile', { token: t })
  const cash = (u) =>
    POST('/api/admin/membership/payments', { token: t, body: { user_id: u.user.id, amount: DUES, entry_type: 'cash_payment' } })
  const lapse = (u) => POST(`/api/admin/membership/users/${u.user.id}/next-due`, { token: t, body: { next_due_at: PAST } })
  const roleOf = async (u) => (await GET(`/api/users/${u.user.id}`, { token: u.token })).json?.data?.role
  const open = async (u) =>
    ((await GET('/api/admin/membership/proposals?status=open', { token: t })).json?.data ?? []).filter((p) => p.user_id === u.user.id)
  const auditsFor = async (type, u) =>
    ((await GET(`/api/admin/audit-logs?event_type=${type}&per_page=100`, { token: t })).json?.data ?? []).filter((a) => a.user_id === u.user.id)
  const sinceLapse = async (u) => {
    await cash(u)
    await lapse(u)
    await reconcile()
  }

  // A member who signed up here: checkout, then the webhook links them.
  const cara = await account('scope_cara')
  const linked = await webhook('checkout.session.completed', {
    id: `cs_scope_${cara.user.id}`,
    client_reference_id: cara.user.id,
    customer: `cus_scope_cara_${cara.user.id}`,
    subscription: `sub_scope_cara_${cara.user.id}`,
    mode: 'subscription',
  })
  assertEq('scopes/checkout-linked', 200, linked.status, linked.text.slice(0, 200))
  const cid = await account('scope_cid')
  await webhook('checkout.session.completed', {
    id: `cs_scope_${cid.user.id}`,
    client_reference_id: cid.user.id,
    customer: `cus_scope_cid_${cid.user.id}`,
    subscription: `sub_scope_cid_${cid.user.id}`,
    mode: 'subscription',
  })
  // And one who pays by other means: no Stripe link at all.
  const nell = await account('scope_nell')

  try {
    // ---- how each arrived ------------------------------------------------------
    assertEq('scopes/the-import-is-an-import', 'import', (await person(ivo))?.arrival, brief(await person(ivo)))
    assertEq('scopes/checkout-is-checkout', 'checkout', (await person(cara))?.arrival, brief(await person(cara)))
    assertEq('scopes/no-link-is-neither', null, (await person(nell))?.arrival, brief(await person(nell)))

    // ---- the rules ---------------------------------------------------------------
    const initial = await automation()
    assertEq(
      'scopes/rules-start-empty',
      JSON.stringify({ everyone: { grant: 'automatic', removal: 'automatic' }, checkout: { grant: 'inherit', removal: 'inherit' }, import: { grant: 'inherit', removal: 'inherit' } }),
      JSON.stringify({ everyone: initial?.everyone, checkout: initial?.checkout, import: initial?.import }),
    )
    // The cutover's rule: imported members' lapses are held for an
    // administrator; everyone else's are made.
    assertEq('scopes/import-rule-set', 200, (await setScope('import', 'inherit', 'shadow')).status)
    assertEq('scopes/import-rule-reads-back', JSON.stringify({ grant: 'inherit', removal: 'shadow' }), JSON.stringify((await automation())?.import))
    assertEq('scopes/a-scope-that-is-not-one-is-refused', 400, (await setScope('role', 'off', 'off')).status)
    assertEq('scopes/everyone-cannot-inherit', 400, (await setScope('everyone', 'inherit', 'automatic')).status)
    assertEq('scopes/a-missing-kind-is-refused', 422, (await PUT('/api/admin/membership/automation', { token: t, body: { scope: 'import', grant: 'off' } })).status)
    assertEq('scopes/refusals-changed-nothing', JSON.stringify({ grant: 'inherit', removal: 'shadow' }), JSON.stringify((await automation())?.import))
    ok(
      'scopes/a-scope-change-is-audited-with-its-scope',
      (await auditsFor('membership_automation_changed', { user: { id: null } })).some(
        (a) => a.actor_id === admin.user.id && a.event_data?.scope === 'import' && a.event_data?.to?.removal === 'shadow',
      ),
      'no membership_automation_changed record naming the import scope',
    )
    assertEq('scopes/what-applies-to-an-import', JSON.stringify({ grant: 'automatic', removal: 'shadow' }), JSON.stringify((await person(ivo))?.effective))
    assertEq('scopes/what-applies-to-checkout', JSON.stringify({ grant: 'automatic', removal: 'automatic' }), JSON.stringify((await person(cara))?.effective))

    // ---- an imported member's lapse is held; the others' are made --------------
    await sinceLapse(ivo)
    await sinceLapse(cara)
    await sinceLapse(nell)
    assertEq('scopes/the-imported-lapse-is-held', 'active', await roleOf(ivo))
    ok('scopes/and-proposed', (await open(ivo)).some((p) => p.kind === 'removal' && p.change === 'tier'), brief(await open(ivo)))
    ok('scopes/the-checkout-lapse-is-made', (await roleOf(cara)) !== 'active', `role ${await roleOf(cara)}`)
    ok('scopes/and-proposes-nothing', (await open(cara)).length === 0, brief(await open(cara)))
    ok('scopes/a-member-with-no-link-follows-everyone', (await roleOf(nell)) !== 'active' && (await open(nell)).length === 0, `role ${await roleOf(nell)}`)

    // ---- a person's rule beats their group's, both ways ---------------------------
    assertEq('scopes/person-rule-set', 200, (await setPerson(ida, 'inherit', 'automatic')).status)
    assertEq('scopes/person-rule-set-the-other-way', 200, (await setPerson(cid, 'inherit', 'shadow')).status)
    const idaRules = await person(ida)
    assertEq('scopes/person-rule-reads-back', JSON.stringify({ arrival: 'import', grant: 'inherit', removal: 'automatic', effective: { grant: 'automatic', removal: 'automatic' } }), JSON.stringify(idaRules))
    ok('scopes/people-with-rules-are-listed', ((await automation())?.people ?? []).some((p) => p.user_id === ida.user.id && p.removal === 'automatic'), brief((await automation())?.people))
    ok(
      'scopes/a-person-rule-is-audited-on-the-person',
      (await auditsFor('membership_automation_changed', ida)).some((a) => a.event_data?.scope === 'user' && a.event_data?.to?.removal === 'automatic'),
      brief(await auditsFor('membership_automation_changed', ida)),
    )
    await sinceLapse(ida)
    await sinceLapse(cid)
    ok('scopes/an-imported-member-set-to-automatic-lapses-at-once', (await roleOf(ida)) !== 'active' && (await open(ida)).length === 0, `role ${await roleOf(ida)} ${brief(await open(ida))}`)
    assertEq('scopes/a-checkout-member-set-to-shadow-is-held', 'active', await roleOf(cid))
    ok('scopes/and-is-proposed', (await open(cid)).some((p) => p.kind === 'removal'), brief(await open(cid)))
    // Cleared, they follow their group again.
    assertEq('scopes/person-rule-cleared', 200, (await setPerson(cid, 'inherit', 'inherit')).status)
    assertEq('scopes/cleared-follows-the-group', JSON.stringify({ grant: 'automatic', removal: 'automatic' }), JSON.stringify((await person(cid))?.effective))
    assertEq('scopes/a-person-rule-for-nobody-is-404', 404, (await PUT('/api/admin/membership/users/00000000-0000-0000-0000-000000000000/automation', { token: t, body: { grant: 'off', removal: 'off' } })).status)

    // ---- a merge keeps a person's rule ------------------------------------------------
    // The absorbed account has one, the survivor none: it moves.
    const kim = await account('scope_kim')
    const kit = await account('scope_kit')
    await setPerson(kit, 'off', 'inherit')
    const mergePath = `/api/admin/users/${kim.user.id}/merge`
    const preview = await POST(`${mergePath}/preview`, { token: t, body: { absorbed_id: kit.user.id } })
    const codes = (preview.json?.data?.warnings ?? []).map((w) => w.code)
    const merged = await POST(mergePath, { token: t, body: { absorbed_id: kit.user.id, acknowledged: codes } })
    assertEq('scopes/merge-accepted', 200, merged.status, merged.text.slice(0, 300))
    assertEq('scopes/the-absorbed-rule-moves-to-the-survivor', JSON.stringify({ grant: 'off', removal: 'inherit' }), JSON.stringify(await person(kim).then((p) => ({ grant: p?.grant, removal: p?.removal }))))

    // ---- an imported payer of the dues at a legacy price is on the standard plan -----
    // Each payment credits the ledger first, so these are people with no
    // other case to disturb: pat (imported) and cid (checkout).
    const paid = (u, cus, id, amount) =>
      webhook('invoice.paid', { id, customer: cus, amount_paid: amount, lines: { data: [{ price: { id: 'price_legacy_scope' }, quantity: 1 }] } })
    const unresolved = async (u) => (await auditsFor('membership_price_unresolved', u)).length
    const patCus = `cus_scope_pat_${pat.user.id}`
    const cidCus = `cus_scope_cid_${cid.user.id}`
    assertEq('scopes/legacy-invoice-accepted', 200, (await paid(pat, patCus, `in_scope_pat_1_${RUN_TAG}_${pat.user.id}`, DUES_CENTS + 50)).status)
    assertEq('scopes/an-imported-payer-of-the-dues-is-not-unresolved', 0, await unresolved(pat))
    await paid(pat, patCus, `in_scope_pat_2_${RUN_TAG}_${pat.user.id}`, DUES_CENTS - 1)
    assertEq('scopes/an-imported-payer-of-less-is-unresolved', 1, await unresolved(pat))
    await paid(cid, cidCus, `in_scope_cid_1_${RUN_TAG}_${cid.user.id}`, DUES_CENTS + 50)
    assertEq('scopes/a-checkout-payer-at-a-price-no-plan-claims-is-unresolved', 1, await unresolved(cid))
  } finally {
    const back = [
      await setScope('everyone', 'automatic', 'automatic'),
      await setScope('checkout', 'inherit', 'inherit'),
      await setScope('import', 'inherit', 'inherit'),
      await setPerson(ida, 'inherit', 'inherit'),
      await setPerson(cid, 'inherit', 'inherit'),
    ]
    ok('scopes/rules-put-back', back.every((r) => r.status === 200), back.map((r) => r.status).join(','))
  }
})
