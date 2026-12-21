// Tier: membership dues ledger, over a simulated Stripe API.
//
// The destination is css-stripe-sink, an in-repo fake started by stack.sh. This
// tier is the only place the whole membership lifecycle is proven end to end
// against a running server: the pure functions (plan_role_transition,
// advance_period, dues_due) and the signature verifier are unit-tested, but none
// of that shows a real payment moving a real member's role and balance.
//
// Every claim carries TWO oracles at once -- the ledger balance AND the role --
// through the shared, self-tested invariant (journeys/stripe-invariants.mjs),
// whose broken worlds are proven to fire in journeys/stripe-selftest.mjs. It
// exercises:
//   * a signed invoice.paid grants membership (balance 0 after the first dues,
//     role Member, enrolled);
//   * a redelivered invoice.paid posts nothing a second time (idempotency);
//   * a forged signature is refused (401);
//   * a missed renewal lapses the member -- balance stays non-negative, role
//     drops, and login still works (billing never touches is_active);
//   * a cash payment starts a FRESH membership with no back-charge;
//   * an enrolled Staff who lapses returns as a plain Member, never Staff;
//   * the last admin is never demoted, even owing dues;
//   * a paid invoice whose webhook was withheld is caught by the reconcile poll.
//   * a member on a plan of their own is charged that plan's dues on that
//     plan's period and lapses to that plan's role, while a member on the
//     default plan is still charged what [membership] says (#270).
//
// WHAT THIS DOES NOT PROVE: the module-disabled behaviour (webhook 404) or
// cash-only operation with Stripe off -- both need a server with the module
// configured differently than this stack runs it; they are covered by the config
// guards and the contract matrix. The webhook wire format is the fake's, which
// accepts what this server's verifier expects.

import { createHmac } from 'node:crypto'

import { main, ok, assertEq, GET, POST, PUT, DELETE, account, adminAccount, login } from './lib.mjs'
import { membershipHonored } from '../journeys/stripe-invariants.mjs'

const SINK = process.env.CSS_STRIPE_SINK_URL ?? 'http://127.0.0.1:4391'

// MUST match e2e/stack-config.toml's [stripe]/[membership] blocks.
const WEBHOOK_SECRET = 'e2e-stripe-webhook-secret'
const DUES = 10 // due_amount = "10.00"
const DUES_CENTS = DUES * 100
const PAST = '2000-01-01T00:00:00Z'

// --- the fake Stripe's control surface --------------------------------------
async function sinkReset() {
  await fetch(`${SINK}/_control/reset`, { method: 'POST' })
}
async function sinkPaidInvoice(customer, id, amountCents) {
  await fetch(`${SINK}/_control/paid-invoice`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ customer, id, amount_paid: amountCents, currency: 'usd' }),
  })
}

// --- signed Stripe webhooks -------------------------------------------------
function stripeSignature(raw) {
  const t = Math.floor(Date.now() / 1000)
  const v1 = createHmac('sha256', WEBHOOK_SECRET).update(`${t}.${raw}`).digest('hex')
  return `t=${t},v1=${v1}`
}
function webhook(type, object) {
  const event = { type, data: { object } }
  const raw = JSON.stringify(event)
  return POST('/api/stripe/webhook', {
    body: event,
    headers: { 'Stripe-Signature': stripeSignature(raw) },
  })
}

// --- reads / admin actions --------------------------------------------------
async function view(token) {
  const res = await GET('/api/membership', { token })
  return res.json?.data ?? {}
}
async function roleOf(id, token) {
  const res = await GET(`/api/users/${id}`, { token })
  return res.json?.data?.role
}
function reconcile(adminToken) {
  return POST('/api/admin/membership/reconcile', { token: adminToken })
}
function setNextDue(id, when, adminToken) {
  return POST(`/api/admin/membership/users/${id}/next-due`, {
    token: adminToken,
    body: { next_due_at: when },
  })
}
function cash(id, amount, adminToken) {
  return POST('/api/admin/membership/payments', {
    token: adminToken,
    body: { user_id: id, amount, entry_type: 'cash_payment' },
  })
}
function setRole(id, role, adminToken) {
  return PUT(`/api/admin/users/${id}/role`, { token: adminToken, body: { role } })
}

// Assert both oracles at once: the role and the ledger state must match `model`.
async function assertMembership(name, member, model) {
  const v = await view(member.token)
  const role = await roleOf(member.user.id, member.token)
  const observed = { role, enrolled: v.enrolled, balance: v.balance }
  const violation = membershipHonored(model, observed)
  ok(name, violation === null, violation ?? `observed ${JSON.stringify(observed)}`)
  return { v, role }
}

await main(async () => {
  const admin = await adminAccount('stripe_admin')
  await sinkReset()

  // ---- A. subscription lifecycle: signed invoice.paid grants membership -----
  const member = await account('stripe')
  const cus = `cus_${member.username}`
  const sub = `sub_${member.username}`

  const checkout = await POST('/api/stripe/checkout', {
    token: member.token,
    body: { mode: 'subscription' },
  })
  assertEq('stripe/checkout-accepted', 200, checkout.status)
  ok('stripe/checkout-returns-a-url', typeof checkout.json?.data?.url === 'string', checkout.text.slice(0, 200))

  // Stripe reports the session completed (links customer + subscription)...
  const completed = await webhook('checkout.session.completed', {
    id: `cs_${member.username}`,
    client_reference_id: member.user.id,
    customer: cus,
    subscription: sub,
    mode: 'subscription',
  })
  assertEq('stripe/checkout-completed-accepted', 200, completed.status)

  // ...then the first invoice is paid, which credits the ledger and, because the
  // balance now covers a period, starts the membership (first dues deducted).
  const paid = await webhook('invoice.paid', { id: 'in_1', customer: cus, amount_paid: DUES_CENTS })
  assertEq('stripe/invoice-paid-accepted', 200, paid.status)

  await assertMembership('stripe/paid-member-is-granted', member, {
    role: 'active',
    enrolled: true,
    balance: 0,
    nonNegative: true,
  })
  const afterPaid = await view(member.token)
  ok('stripe/member-has-a-subscription', afterPaid.has_subscription === true, JSON.stringify(afterPaid))

  // ---- B. a redelivered webhook posts nothing a second time -----------------
  const dup = await webhook('invoice.paid', { id: 'in_1', customer: cus, amount_paid: DUES_CENTS })
  assertEq('stripe/duplicate-invoice-accepted', 200, dup.status)
  await assertMembership('stripe/duplicate-invoice-is-idempotent', member, {
    role: 'active',
    enrolled: true,
    balance: 0, // not +10 (double credit) and not -10 (double dues)
    nonNegative: true,
  })

  // ---- C. a forged signature is refused before it can change anything -------
  const forged = await POST('/api/stripe/webhook', {
    body: { type: 'invoice.paid', data: { object: { id: 'in_x', customer: cus, amount_paid: 999999 } } },
    headers: { 'Stripe-Signature': 't=1,v1=deadbeef' },
  })
  assertEq('stripe/forged-webhook-refused', 401, forged.status)

  // ---- D. a missed renewal lapses the member, non-negative, login intact ----
  // Precondition before the success indicator: they ARE a member now, so the
  // later downgrade is proof the lapse acted, not proof it never took effect.
  ok('stripe/member-before-lapse', (await roleOf(member.user.id, member.token)) === 'active')
  await setNextDue(member.user.id, PAST, admin.token)
  const lapseRun = await reconcile(admin.token)
  assertEq('stripe/reconcile-accepted', 200, lapseRun.status)
  ok('stripe/reconcile-ok', lapseRun.json?.data?.ok === true, lapseRun.text.slice(0, 200))

  await assertMembership('stripe/unpaid-member-lapses', member, {
    role: 'historical',
    enrolled: false,
    balance: 0, // never driven negative
    nonNegative: true,
  })
  // Second oracle on "keep login": a lapsed member can still authenticate.
  const relogin = await login(member.username)
  assertEq('stripe/lapsed-member-can-still-log-in', 200, relogin.status)

  // ---- E. a cash payment starts a FRESH membership, no back-charge ----------
  const cashRes = await cash(member.user.id, '10.00', admin.token)
  assertEq('stripe/cash-accepted', 200, cashRes.status)
  ok('stripe/cash-posted', cashRes.json?.data?.posted === true, cashRes.text.slice(0, 200))
  await assertMembership('stripe/cash-restores-membership', member, {
    role: 'active',
    enrolled: true,
    balance: 0, // the gap is forgiven: not -10 owed from the lapsed period
    nonNegative: true,
  })

  // ---- F. an enrolled Staff who lapses returns as a plain Member ------------
  const promote = await setRole(member.user.id, 'staff', admin.token)
  assertEq('stripe/promote-to-staff-accepted', 200, promote.status)
  ok('stripe/is-staff-before-lapse', (await roleOf(member.user.id, member.token)) === 'staff')

  await setNextDue(member.user.id, PAST, admin.token)
  await reconcile(admin.token)
  await assertMembership('stripe/enrolled-staff-lapses-to-historical', member, {
    role: 'historical',
    enrolled: false,
    nonNegative: true,
  })

  await cash(member.user.id, '10.00', admin.token)
  await assertMembership('stripe/returning-staff-comes-back-as-member', member, {
    role: 'active', // NOT staff -- elevated roles are never auto-restored
    enrolled: true,
    nonNegative: true,
  })

  // ---- G. the last admin is never demoted, even owing dues ------------------
  // Enrol the admin (they keep Admin -- a grant never lowers an elevated role),
  // then lapse them: the guard must refuse the demotion.
  await cash(admin.user.id, '10.00', admin.token)
  ok('stripe/admin-still-admin-after-enrolling', (await roleOf(admin.user.id, admin.token)) === 'admin')
  await setNextDue(admin.user.id, PAST, admin.token)
  await reconcile(admin.token)
  ok(
    'stripe/last-admin-is-never-demoted',
    (await roleOf(admin.user.id, admin.token)) === 'admin',
    'the last admin was downgraded on lapse -- the guard did not fire',
  )

  // ---- H. a withheld webhook is caught by the reconcile poll ----------------
  const member2 = await account('stripe2')
  const cus2 = `cus_${member2.username}`
  // Link the customer via checkout completion, but WITHHOLD the invoice.paid
  // webhook; seed the payment only into Stripe, so only the poll can find it.
  await webhook('checkout.session.completed', {
    id: `cs_${member2.username}`,
    client_reference_id: member2.user.id,
    customer: cus2,
    subscription: `sub_${member2.username}`,
    mode: 'subscription',
  })
  await sinkPaidInvoice(cus2, 'in_withheld', DUES_CENTS)
  // Precondition: with no webhook and no reconcile yet, they are not a member.
  await assertMembership('stripe/withheld-payment-not-yet-a-member', member2, {
    enrolled: false,
  })
  const pollRun = await reconcile(admin.token)
  assertEq('stripe/poll-reconcile-accepted', 200, pollRun.status)
  await assertMembership('stripe/poll-backbone-credits-withheld-payment', member2, {
    role: 'active',
    enrolled: true,
    balance: 0,
    nonNegative: true,
  })

  // ---- I. one member, two Stripe customers (#118) ------------------------------
  // A member who changed the email they gave Stripe, or who was merged out of a
  // ToolPass record and a Stripe-only record, is known to Stripe by two
  // customer ids. Money on EITHER must reach the ledger, and the member is "on
  // a subscription" while ANY of them carries one. Before #118 the second
  // checkout overwrote the first customer id and a payment on the old one found
  // no account -- the webhook answered 200 (handled: false), which stops Stripe
  // retrying, so the payment was simply never recorded.
  const member3 = await account('stripe3')
  const cusA = `cus_${member3.username}_a`
  const cusB = `cus_${member3.username}_b`
  for (const [cus, sub] of [[cusA, `sub_${member3.username}_a`], [cusB, `sub_${member3.username}_b`]]) {
    const done = await webhook('checkout.session.completed', {
      id: `cs_${cus}`,
      client_reference_id: member3.user.id,
      customer: cus,
      subscription: sub,
      mode: 'subscription',
    })
    assertEq(`stripe/second-customer-links/${cus}`, 200, done.status)
  }
  const ledgerBefore = await GET(`/api/admin/membership/users/${member3.user.id}/ledger`, { token: admin.token })
  const stripeEntries = (r) => (r.json?.data ?? []).filter((e) => e.external_reference).map((e) => e.external_reference)
  assertEq('stripe/two-customers-no-money-yet', 0, stripeEntries(ledgerBefore).length, JSON.stringify(ledgerBefore.json?.data))

  // Money on the FIRST customer, after the second was linked: this is the
  // payment that used to vanish.
  const paidOnA = await webhook('invoice.paid', { id: 'in_a', customer: cusA, amount_paid: DUES_CENTS })
  assertEq('stripe/payment-on-first-customer-accepted', 200, paidOnA.status)
  ok('stripe/payment-on-first-customer-handled', paidOnA.json?.data?.handled === true, paidOnA.text.slice(0, 200))
  const paidOnB = await webhook('invoice.paid', { id: 'in_b', customer: cusB, amount_paid: DUES_CENTS })
  ok('stripe/payment-on-second-customer-handled', paidOnB.json?.data?.handled === true, paidOnB.text.slice(0, 200))
  const ledgerAfter = await GET(`/api/admin/membership/users/${member3.user.id}/ledger`, { token: admin.token })
  const refs = stripeEntries(ledgerAfter)
  ok(
    'stripe/ledger-records-both-customers',
    refs.includes('in_a') && refs.includes('in_b'),
    `ledger references: ${JSON.stringify(refs)}`
  )
  await assertMembership('stripe/two-customers-member-is-paid-up', member3, {
    role: 'active',
    enrolled: true,
    // Two periods paid, one deducted on enrolment: one period in credit.
    balance: DUES,
    nonNegative: true,
  })

  // Only ONE subscription need be live. Cancel A: still subscribed through B.
  // Cancel B too: no longer subscribed. Asserted from both sides so a
  // has_subscription that ignored the table (always true, or always the
  // first row) fails one of the two.
  const viewBoth = await view(member3.token)
  ok('stripe/two-customers-has-subscription', viewBoth.has_subscription === true, JSON.stringify(viewBoth))
  // #150: the customers are visible, to the member and to an admin, with the
  // one checkout would use marked -- and a plain other member cannot see them.
  const customersOf = async (token) => (await GET(`/api/users/${member3.user.id}/stripe-customers`, { token })).json?.data ?? []
  const asAdmin = await GET(`/api/users/${member3.user.id}/stripe-customers`, { token: admin.token })
  assertEq('stripe/customers-visible-to-admin', 200, asAdmin.status, asAdmin.text.slice(0, 200))
  assertEq('stripe/customers-lists-both', 2, (asAdmin.json?.data ?? []).length, JSON.stringify(asAdmin.json?.data))
  const asSelf = await GET(`/api/users/${member3.user.id}/stripe-customers`, { token: member3.token })
  assertEq('stripe/customers-visible-to-self', 200, asSelf.status)
  const asOther = await GET(`/api/users/${member3.user.id}/stripe-customers`, { token: member2.token })
  assertEq('stripe/customers-hidden-from-another-member', 403, asOther.status)
  ok('stripe/exactly-one-customer-is-current', (await customersOf(admin.token)).filter((c) => c.current).length === 1, JSON.stringify(await customersOf(admin.token)))
  const cancelA = await webhook('customer.subscription.deleted', { id: `sub_${member3.username}_a`, customer: cusA })
  assertEq('stripe/cancel-first-accepted', 200, cancelA.status)
  const viewOne = await view(member3.token)
  ok('stripe/one-live-subscription-still-counts', viewOne.has_subscription === true, JSON.stringify(viewOne))
  // After A's cancellation, B (the one still subscribed) is current.
  const afterCancelA = await customersOf(admin.token)
  assertEq('stripe/current-follows-the-live-subscription', cusB, afterCancelA.find((c) => c.current)?.customer_id, JSON.stringify(afterCancelA))
  const cancelB = await webhook('customer.subscription.deleted', { id: `sub_${member3.username}_b`, customer: cusB })
  assertEq('stripe/cancel-second-accepted', 200, cancelB.status)
  const viewNone = await view(member3.token)
  ok('stripe/no-live-subscription-after-both-cancel', viewNone.has_subscription === false, JSON.stringify(viewNone))

  // A customer id already linked to someone else is never silently re-homed.
  const intruder = await account('stripe4')
  const steal = await webhook('checkout.session.completed', {
    id: `cs_steal_${intruder.username}`,
    client_reference_id: intruder.user.id,
    customer: cusA,
    subscription: `sub_steal`,
    mode: 'subscription',
  })
  ok('stripe/foreign-customer-is-not-rehomed', steal.status !== 200 || steal.json?.data?.handled !== true, `steal -> ${steal.status} ${steal.text.slice(0, 200)}`)
  const stillA = await webhook('invoice.paid', { id: 'in_a2', customer: cusA, amount_paid: DUES_CENTS })
  const ledgerFinal = await GET(`/api/admin/membership/users/${member3.user.id}/ledger`, { token: admin.token })
  ok('stripe/foreign-customer-money-stays-with-its-owner', stripeEntries(ledgerFinal).includes('in_a2'), `after steal attempt, in_a2 -> handled=${stillA.json?.data?.handled}; refs ${JSON.stringify(stripeEntries(ledgerFinal))}`)

  // ---- J. membership plans (#270) -------------------------------------------
  // A plan is a row; the default plan is the one [membership] describes. Two
  // members, one on each, paid the SAME money at the SAME moment, must end up
  // in different places -- which is the whole feature, and is why every claim
  // below is made about both of them.
  const plans = async () => (await GET('/api/admin/membership/plans', { token: admin.token })).json?.data ?? []
  const daysUntil = (iso) => (new Date(iso).getTime() - Date.now()) / 86_400_000
  const setPlan = (id, planId) =>
    PUT(`/api/admin/membership/users/${id}/plan`, { token: admin.token, body: { plan_id: planId } })

  // The default plan reports the configuration's terms, not its row's
  // placeholders: this is what makes an upgrade charge what it charged before.
  const before = await plans()
  const defaults = before.filter((p) => p.is_default)
  assertEq('stripe/plans/exactly-one-default', 1, defaults.length, JSON.stringify(before))
  const dflt = defaults[0] ?? {}
  assertEq('stripe/plans/default-dues-are-the-configured-dues', '10.00', dflt.due_amount)
  assertEq('stripe/plans/default-period-is-the-configured-period', 'monthly', dflt.due_period)
  assertEq('stripe/plans/default-name-is-the-configured-name', 'CSS E2E Membership', dflt.name)
  assertEq('stripe/plans/default-lapsed-role-is-the-configured-one', 'historical', dflt.lapsed_role)

  const planMember = await account('stripe5')
  const defaultMember = await account('stripe6')
  const planName = `Reduced ${planMember.username}`
  const REDUCED = 4 // dollars, per quarter; less than the default's 10 per month
  const created = await POST('/api/admin/membership/plans', {
    token: admin.token,
    body: { name: planName, due_amount: '4.00', due_period: 'quarterly', lapsed_role: 'guest' },
  })
  assertEq('stripe/plans/create-accepted', 200, created.status, created.text.slice(0, 200))
  const plan = created.json?.data ?? {}
  ok('stripe/plans/created-plan-is-listed', (await plans()).some((p) => p.id === plan.id && p.due_amount === '4.00' && p.due_period === 'quarterly'), JSON.stringify(await plans()))

  // What a plan may not be. Each is refused, and the list is unchanged after.
  const listed = (await plans()).length
  const refuse = async (name, body, status) => {
    const res = await POST('/api/admin/membership/plans', { token: admin.token, body })
    assertEq(`stripe/plans/refused/${name}`, status, res.status, res.text.slice(0, 200))
  }
  const good = { name: `Other ${planMember.username}`, due_amount: '5.00', due_period: 'monthly', lapsed_role: 'historical' }
  await refuse('free', { ...good, due_amount: '0.00' }, 400)
  await refuse('negative-dues', { ...good, due_amount: '-1.00' }, 400)
  await refuse('unknown-period', { ...good, due_period: 'weekly' }, 400)
  await refuse('lapse-that-takes-nothing-away', { ...good, lapsed_role: 'active' }, 400)
  // #271: dues never grant staff or admin, a plan's tier is a tier, and the
  // lapsed role is judged against the plan's own tier.
  await refuse('tier-above-active', { ...good, member_role: 'staff' }, 400)
  await refuse('tier-that-is-admin', { ...good, member_role: 'admin' }, 400)
  await refuse('tier-that-is-no-tier', { ...good, member_role: 'member' }, 400)
  await refuse('lapse-to-the-plans-own-tier', { ...good, member_role: 'historical', lapsed_role: 'historical' }, 400)
  await refuse('same-name-in-another-case', { ...good, name: planName.toUpperCase() }, 409)
  await refuse('the-default-plans-name', { ...good, name: 'css e2e membership' }, 409)
  assertEq('stripe/plans/refusals-created-nothing', listed, (await plans()).length)

  // The default plan's terms are the configuration's and are not edited here;
  // it cannot be archived or deleted, because it is where everyone else is.
  const editDefault = await PUT(`/api/admin/membership/plans/${dflt.id}`, { token: admin.token, body: { due_amount: '1.00' } })
  assertEq('stripe/plans/default-dues-not-editable-here', 400, editDefault.status, editDefault.text.slice(0, 200))
  const archiveDefault = await POST(`/api/admin/membership/plans/${dflt.id}/archive`, { token: admin.token, body: { archived: true } })
  assertEq('stripe/plans/default-cannot-be-archived', 400, archiveDefault.status)
  const deleteDefault = await DELETE(`/api/admin/membership/plans/${dflt.id}`, { token: admin.token })
  assertEq('stripe/plans/default-cannot-be-deleted', 400, deleteDefault.status)
  assertEq('stripe/plans/default-still-charges-the-configured-dues', '10.00', (await plans()).find((p) => p.is_default)?.due_amount)

  // One member goes on the plan. Both then pay the plan's dues, 4.00.
  const assigned = await setPlan(planMember.user.id, plan.id)
  assertEq('stripe/plans/assign-accepted', 200, assigned.status, assigned.text.slice(0, 200))
  assertEq('stripe/plans/member-sees-their-plan', planName, (await view(planMember.token)).plan_name)
  assertEq('stripe/plans/other-member-sees-the-default-plan', 'CSS E2E Membership', (await view(defaultMember.token)).plan_name)
  await cash(planMember.user.id, '4.00', admin.token)
  await cash(defaultMember.user.id, '4.00', admin.token)

  // On the plan, 4.00 is a period: a membership starts, a quarter long.
  const started = await assertMembership('stripe/plans/plan-dues-start-a-membership', planMember, {
    role: 'active',
    enrolled: true,
    balance: 0,
    nonNegative: true,
  })
  const quarter = daysUntil(started.v.next_due_at)
  ok('stripe/plans/plan-period-is-a-quarter', quarter > 85 && quarter < 95, `next due in ${quarter} days`)
  // On the default plan, the same 4.00 is not: dues there are 10.00.
  await assertMembership('stripe/plans/same-money-is-not-a-period-on-the-default-plan', defaultMember, {
    enrolled: false,
    balance: REDUCED,
    nonNegative: true,
  })
  await cash(defaultMember.user.id, '6.00', admin.token)
  const startedDefault = await assertMembership('stripe/plans/default-dues-start-a-membership', defaultMember, {
    role: 'active',
    enrolled: true,
    balance: 0,
    nonNegative: true,
  })
  const month = daysUntil(startedDefault.v.next_due_at)
  ok('stripe/plans/default-period-is-a-month', month > 27 && month < 32, `next due in ${month} days`)
  const counted = (await plans()).find((p) => p.id === plan.id) ?? {}
  assertEq('stripe/plans/plan-counts-its-enrolled-member', 1, counted.enrolled, JSON.stringify(counted))
  assertEq('stripe/plans/plan-counts-its-assigned-member', 1, counted.assigned, JSON.stringify(counted))

  // Renewal, at the plan's dues and period. Both hold 4.00 and both fell due
  // yesterday: the plan member renews for another quarter; the default-plan
  // member cannot cover 10.00 and lapses to the configured role.
  const yesterday = new Date(Date.now() - 86_400_000).toISOString()
  await cash(planMember.user.id, '4.00', admin.token)
  await cash(defaultMember.user.id, '4.00', admin.token)
  await setNextDue(planMember.user.id, yesterday, admin.token)
  await setNextDue(defaultMember.user.id, yesterday, admin.token)
  const renewRun = await reconcile(admin.token)
  ok('stripe/plans/renewal-reconcile-ok', renewRun.json?.data?.ok === true, renewRun.text.slice(0, 200))
  const renewed = await assertMembership('stripe/plans/member-renews-at-the-plan-dues', planMember, {
    role: 'active',
    enrolled: true,
    balance: 0, // 4.00 charged; at the default's 10.00 they would have lapsed
    nonNegative: true,
  })
  const nextQuarter = daysUntil(renewed.v.next_due_at)
  ok('stripe/plans/renewal-advances-a-quarter', nextQuarter > 84 && nextQuarter < 94, `next due in ${nextQuarter} days`)
  await assertMembership('stripe/plans/default-member-lapses-to-the-configured-role', defaultMember, {
    role: 'historical',
    enrolled: false,
    balance: REDUCED, // not charged: a lapse carries no debt
    nonNegative: true,
  })

  // A lapse on the plan drops to the PLAN's lapsed role, not the configured one.
  await setNextDue(planMember.user.id, PAST, admin.token)
  await reconcile(admin.token)
  await assertMembership('stripe/plans/plan-member-lapses-to-the-plan-role', planMember, {
    role: 'guest',
    enrolled: false,
    balance: 0,
    nonNegative: true,
  })

  // A plan with someone on it is archived, never deleted; archived, it takes
  // nobody new but still serves the member it has.
  const delBusy = await DELETE(`/api/admin/membership/plans/${plan.id}`, { token: admin.token })
  assertEq('stripe/plans/plan-with-a-member-is-not-deleted', 409, delBusy.status, delBusy.text.slice(0, 200))
  ok('stripe/plans/refused-delete-left-the-plan', (await plans()).some((p) => p.id === plan.id))
  const archived = await POST(`/api/admin/membership/plans/${plan.id}/archive`, { token: admin.token, body: { archived: true } })
  assertEq('stripe/plans/archive-accepted', 200, archived.status, archived.text.slice(0, 200))
  ok('stripe/plans/archived-is-reported', archived.json?.data?.archived === true, archived.text.slice(0, 200))
  const lateJoin = await setPlan(defaultMember.user.id, plan.id)
  assertEq('stripe/plans/archived-plan-takes-no-new-member', 400, lateJoin.status, lateJoin.text.slice(0, 200))
  assertEq('stripe/plans/refused-join-left-the-member-on-the-default', 'CSS E2E Membership', (await view(defaultMember.token)).plan_name)
  await cash(planMember.user.id, '4.00', admin.token)
  await assertMembership('stripe/plans/archived-plan-still-serves-its-member', planMember, {
    role: 'active',
    enrolled: true,
    balance: 0,
    nonNegative: true,
  })

  // An edit applies from the next renewal: nothing is charged at the edit.
  const restored = await POST(`/api/admin/membership/plans/${plan.id}/archive`, { token: admin.token, body: { archived: false } })
  assertEq('stripe/plans/restore-accepted', 200, restored.status)
  const raised = await PUT(`/api/admin/membership/plans/${plan.id}`, { token: admin.token, body: { due_amount: '6.00' } })
  assertEq('stripe/plans/edit-accepted', 200, raised.status, raised.text.slice(0, 200))
  assertEq('stripe/plans/edit-kept-the-fields-it-did-not-name', 'quarterly', raised.json?.data?.due_period, raised.text.slice(0, 200))
  await assertMembership('stripe/plans/edit-charges-nothing-now', planMember, { role: 'active', enrolled: true, balance: 0 })
  await cash(planMember.user.id, '4.00', admin.token)
  await setNextDue(planMember.user.id, yesterday, admin.token)
  await reconcile(admin.token)
  await assertMembership('stripe/plans/old-dues-no-longer-cover-a-renewal', planMember, {
    role: 'guest',
    enrolled: false,
    balance: REDUCED,
    nonNegative: true,
  })

  // Back on the default plan (stored as no plan), the plan can go.
  const back = await setPlan(planMember.user.id, null)
  assertEq('stripe/plans/move-to-default-accepted', 200, back.status, back.text.slice(0, 200))
  assertEq('stripe/plans/moved-member-sees-the-default-plan', 'CSS E2E Membership', (await view(planMember.token)).plan_name)
  const delFree = await DELETE(`/api/admin/membership/plans/${plan.id}`, { token: admin.token })
  assertEq('stripe/plans/empty-plan-is-deleted', 200, delFree.status, delFree.text.slice(0, 200))
  ok('stripe/plans/deleted-plan-is-gone', !(await plans()).some((p) => p.id === plan.id))

  // ---- K. a plan names the tier it grants (#271) ---------------------------
  // A plan that says nothing grants the configured member role.
  assertEq('stripe/tiers/unnamed-tier-is-the-configured-one', 'active', plan.member_role, JSON.stringify(plan))
  assertEq('stripe/tiers/default-tier-is-the-configured-one', 'active', dflt.member_role, JSON.stringify(dflt))
  const tierDefault = await PUT(`/api/admin/membership/plans/${dflt.id}`, { token: admin.token, body: { member_role: 'historical' } })
  assertEq('stripe/tiers/default-tier-not-editable-here', 400, tierDefault.status, tierDefault.text.slice(0, 200))

  const supporter = await account('stripe7')
  const bystander = await account('stripe8')
  const raisedByHand = await account('stripe9')
  const supCreated = await POST('/api/admin/membership/plans', {
    token: admin.token,
    body: { name: `Supporter ${supporter.username}`, due_amount: '2.00', due_period: 'monthly', member_role: 'historical', lapsed_role: 'guest' },
  })
  assertEq('stripe/tiers/supporter-plan-accepted', 200, supCreated.status, supCreated.text.slice(0, 200))
  const sup = supCreated.json?.data ?? {}
  assertEq('stripe/tiers/supporter-plan-reports-its-tier', 'historical', sup.member_role, JSON.stringify(sup))

  // Someone not enrolled holds nothing a plan gave: putting them on one moves
  // no role. (Precondition first: they start as a guest.)
  await assertMembership('stripe/tiers/bystander-starts-a-guest', bystander, { role: 'guest', enrolled: false, balance: 0 })
  await setPlan(bystander.user.id, sup.id)
  await assertMembership('stripe/tiers/assignment-alone-grants-nothing', bystander, { role: 'guest', enrolled: false, balance: 0 })

  // Paying the supporter dues grants the supporter tier, not a full membership.
  await setPlan(supporter.user.id, sup.id)
  await cash(supporter.user.id, '2.00', admin.token)
  await assertMembership('stripe/tiers/supporter-dues-grant-the-plans-tier', supporter, { role: 'historical', enrolled: true, balance: 0 })

  // An enrolled member's tier follows them between plans, both ways, at once.
  const up = await setPlan(supporter.user.id, null)
  assertEq('stripe/tiers/move-up-accepted', 200, up.status, up.text.slice(0, 200))
  await assertMembership('stripe/tiers/move-to-a-full-plan-raises-now', supporter, { role: 'active', enrolled: true, balance: 0 })
  await setPlan(supporter.user.id, sup.id)
  await assertMembership('stripe/tiers/move-back-lowers-now', supporter, { role: 'historical', enrolled: true, balance: 0 })

  // A tier given by hand above the plan's is not the plan's to move.
  await setPlan(raisedByHand.user.id, sup.id)
  await cash(raisedByHand.user.id, '2.00', admin.token)
  const madeStaff = await PUT(`/api/admin/users/${raisedByHand.user.id}/role`, { token: admin.token, body: { role: 'staff' } })
  assertEq('stripe/tiers/hand-raise-accepted', 200, madeStaff.status, madeStaff.text.slice(0, 200))
  await setPlan(raisedByHand.user.id, null)
  await assertMembership('stripe/tiers/plan-change-leaves-a-hand-raised-tier', raisedByHand, { role: 'staff', enrolled: true, balance: 0 })
  await setPlan(raisedByHand.user.id, sup.id)
  await assertMembership('stripe/tiers/and-does-not-lower-it-either', raisedByHand, { role: 'staff', enrolled: true, balance: 0 })

  // Editing the plan's tier moves its enrolled members now, and only them.
  const promoted = await PUT(`/api/admin/membership/plans/${sup.id}`, { token: admin.token, body: { member_role: 'active', lapsed_role: 'historical' } })
  assertEq('stripe/tiers/tier-edit-accepted', 200, promoted.status, promoted.text.slice(0, 200))
  await assertMembership('stripe/tiers/tier-edit-raises-the-enrolled-member', supporter, { role: 'active', enrolled: true, balance: 0 })
  await assertMembership('stripe/tiers/tier-edit-leaves-the-unenrolled-alone', bystander, { role: 'guest', enrolled: false, balance: 0 })
  await assertMembership('stripe/tiers/tier-edit-leaves-the-hand-raised-alone', raisedByHand, { role: 'staff', enrolled: true, balance: 0 })
  const demoted = await PUT(`/api/admin/membership/plans/${sup.id}`, { token: admin.token, body: { member_role: 'historical', lapsed_role: 'guest' } })
  assertEq('stripe/tiers/tier-edit-back-accepted', 200, demoted.status, demoted.text.slice(0, 200))
  await assertMembership('stripe/tiers/tier-edit-lowers-the-enrolled-member', supporter, { role: 'historical', enrolled: true, balance: 0 })
  const badEdit = await PUT(`/api/admin/membership/plans/${sup.id}`, { token: admin.token, body: { member_role: 'staff' } })
  assertEq('stripe/tiers/tier-edit-above-active-refused', 400, badEdit.status, badEdit.text.slice(0, 200))
  const lapseAbove = await PUT(`/api/admin/membership/plans/${sup.id}`, { token: admin.token, body: { lapsed_role: 'historical' } })
  assertEq('stripe/tiers/lapse-edit-to-the-plans-tier-refused', 400, lapseAbove.status, lapseAbove.text.slice(0, 200))
  await assertMembership('stripe/tiers/refused-edits-moved-nobody', supporter, { role: 'historical', enrolled: true, balance: 0 })

  // A renewal keeps the plan's tier, and a lapse drops below it.
  await cash(supporter.user.id, '2.00', admin.token)
  await setNextDue(supporter.user.id, yesterday, admin.token)
  await reconcile(admin.token)
  await assertMembership('stripe/tiers/renewal-keeps-the-plans-tier', supporter, { role: 'historical', enrolled: true, balance: 0 })
  await setNextDue(supporter.user.id, yesterday, admin.token)
  await reconcile(admin.token)
  await assertMembership('stripe/tiers/lapse-drops-below-the-plans-tier', supporter, { role: 'guest', enrolled: false, balance: 0 })

  // Both kinds of change are on the record. An audit write that the database
  // refuses fails silently, so the record is read back rather than assumed.
  const auditOf = async (type) =>
    (await GET(`/api/admin/audit-logs?event_type=${type}&per_page=100`, { token: admin.token })).text
  ok('stripe/plans/plan-changes-are-audited', (await auditOf('membership_plan_changed')).includes(plan.id), 'no membership_plan_changed record names the plan')
  ok('stripe/tiers/a-tier-edit-names-who-it-moved', (await auditOf('membership_plan_changed')).includes(supporter.user.id), 'no membership_plan_changed record names the supporter')
  ok('stripe/plans/assignments-are-audited', (await auditOf('membership_plan_assigned')).includes(planMember.user.id), 'no membership_plan_assigned record names the member')
})
