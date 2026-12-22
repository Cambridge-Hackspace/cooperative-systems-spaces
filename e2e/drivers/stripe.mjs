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
async function sinkPaidInvoice(customer, id, amountCents, price) {
  await fetch(`${SINK}/_control/paid-invoice`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ customer, id, amount_paid: amountCents, currency: 'usd', ...(price ? { price } : {}) }),
  })
}
// The checkout forms the server has posted to Stripe, oldest first (#273).
async function sinkCheckouts() {
  const res = await fetch(`${SINK}/_control/checkouts`)
  return (await res.json()).checkouts ?? []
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

  // ---- L. per-member dues overrides (#272) ---------------------------------
  // The default plan charges 10.00 a month. One member is given a reduced
  // amount, one an exemption; a third is the control.
  const duesPath = (id) => `/api/admin/membership/users/${id}/dues-override`
  const setOverride = (id, body) => PUT(duesPath(id), { token: admin.token, body })
  const duesOf = async (id) => (await GET(duesPath(id), { token: admin.token })).json?.data ?? {}
  const reduced = await account('stripe10')
  const exempted = await account('stripe11')
  const control = await account('stripe12')

  // What an override may not be. Each is refused and leaves nothing behind.
  const refuseOverride = async (name, body) => {
    const res = await setOverride(reduced.user.id, body)
    assertEq(`stripe/overrides/refused/${name}`, 400, res.status, res.text.slice(0, 200))
  }
  await refuseOverride('zero-amount', { kind: 'amount', amount: '0.00', reason: 'r' })
  await refuseOverride('negative-amount', { kind: 'amount', amount: '-3.00', reason: 'r' })
  await refuseOverride('amount-without-one', { kind: 'amount', reason: 'r' })
  await refuseOverride('exempt-with-an-amount', { kind: 'exempt', amount: '3.00', reason: 'r' })
  await refuseOverride('unknown-kind', { kind: 'free', reason: 'r' })
  await refuseOverride('no-reason', { kind: 'exempt', reason: '  ' })
  await refuseOverride('already-ended', { kind: 'exempt', reason: 'r', ends_at: yesterday })
  assertEq('stripe/overrides/refusals-recorded-nothing', 0, ((await duesOf(reduced.user.id)).history ?? []).length)
  const noneToRemove = await DELETE(duesPath(reduced.user.id), { token: admin.token })
  assertEq('stripe/overrides/nothing-to-remove-is-404', 404, noneToRemove.status, noneToRemove.text.slice(0, 200))
  const peerSet = await PUT(duesPath(reduced.user.id), { token: reduced.token, body: { kind: 'exempt', reason: 'self-service' } })
  assertEq('stripe/overrides/a-member-cannot-exempt-themselves', 403, peerSet.status)
  assertEq('stripe/overrides/and-did-not', 0, ((await duesOf(reduced.user.id)).history ?? []).length)

  // A reduced amount: 3.00 starts a membership that 3.00 does not start for
  // the control, and the member sees what they owe.
  assertEq('stripe/overrides/before-owes-the-plan-dues', '10.00', (await view(reduced.token)).due_amount)
  const setReduced = await setOverride(reduced.user.id, { kind: 'amount', amount: '3.00', reason: 'hardship rate' })
  assertEq('stripe/overrides/amount-accepted', 200, setReduced.status, setReduced.text.slice(0, 200))
  assertEq('stripe/overrides/amount-is-in-force', '3.00', setReduced.json?.data?.due_amount, setReduced.text.slice(0, 300))
  assertEq('stripe/overrides/plan-dues-still-reported', '10.00', setReduced.json?.data?.plan_due_amount, setReduced.text.slice(0, 300))
  assertEq('stripe/overrides/member-sees-what-they-owe', '3.00', (await view(reduced.token)).due_amount)
  await assertMembership('stripe/overrides/setting-an-amount-enrols-nobody-unpaid', reduced, { role: 'guest', enrolled: false, balance: 0 })
  await cash(reduced.user.id, '3.00', admin.token)
  await cash(control.user.id, '3.00', admin.token)
  await assertMembership('stripe/overrides/reduced-dues-start-a-membership', reduced, { role: 'active', enrolled: true, balance: 0 })
  await assertMembership('stripe/overrides/same-money-does-not-for-the-control', control, { role: 'guest', enrolled: false, balance: 3, nonNegative: true })

  // Renewal charges the override, not the plan.
  await cash(reduced.user.id, '3.00', admin.token)
  await setNextDue(reduced.user.id, yesterday, admin.token)
  await reconcile(admin.token)
  await assertMembership('stripe/overrides/renewal-charges-the-override', reduced, { role: 'active', enrolled: true, balance: 0 })

  // An exemption: enrolled at once with no money, charged nothing at renewal,
  // and never lapsed for want of payment.
  const setExempt = await setOverride(exempted.user.id, { kind: 'exempt', reason: 'founding member' })
  assertEq('stripe/overrides/exempt-accepted', 200, setExempt.status, setExempt.text.slice(0, 200))
  assertEq('stripe/overrides/exempt-is-reported', true, setExempt.json?.data?.exempt, setExempt.text.slice(0, 300))
  assertEq('stripe/overrides/exempt-owes-nothing-to-two-places', '0.00', setExempt.json?.data?.due_amount, setExempt.text.slice(0, 300))
  await assertMembership('stripe/overrides/exemption-enrols-at-once', exempted, { role: 'active', enrolled: true, balance: 0 })
  const exemptView = await view(exempted.token)
  assertEq('stripe/overrides/exempt-member-sees-it', true, exemptView.dues_exempt, JSON.stringify(exemptView))
  assertEq('stripe/overrides/exempt-member-owes-nothing', '0.00', exemptView.due_amount, JSON.stringify(exemptView))
  const ledgerOf = async (id) => (await GET(`/api/admin/membership/users/${id}/ledger`, { token: admin.token })).json?.data ?? []
  assertEq('stripe/overrides/exemption-posts-no-ledger-entry', 0, (await ledgerOf(exempted.user.id)).length)
  await setNextDue(exempted.user.id, yesterday, admin.token)
  await reconcile(admin.token)
  await assertMembership('stripe/overrides/exempt-member-does-not-lapse', exempted, { role: 'active', enrolled: true, balance: 0 })
  assertEq('stripe/overrides/exempt-renewal-posts-nothing', 0, (await ledgerOf(exempted.user.id)).length)
  const exemptNext = new Date((await view(exempted.token)).next_due_at).getTime()
  ok('stripe/overrides/exempt-renewal-still-advances-the-clock', exemptNext > Date.now() + 20 * 86_400_000, `next due ${new Date(exemptNext).toISOString()}`)
  const exemptCheckout = await POST('/api/stripe/checkout', { token: exempted.token, body: { mode: 'one_shot' } })
  assertEq('stripe/overrides/exempt-member-is-not-sold-a-period', 400, exemptCheckout.status, exemptCheckout.text.slice(0, 200))

  // A new override replaces the old one and keeps it as history.
  const replaced = await setOverride(reduced.user.id, { kind: 'amount', amount: '5.00', reason: 'rate reviewed' })
  assertEq('stripe/overrides/replacement-accepted', 200, replaced.status, replaced.text.slice(0, 200))
  assertEq('stripe/overrides/replacement-is-in-force', '5.00', replaced.json?.data?.due_amount)
  const hist = replaced.json?.data?.history ?? []
  assertEq('stripe/overrides/history-keeps-both', 2, hist.length, JSON.stringify(hist))
  ok('stripe/overrides/the-replaced-one-is-revoked', hist.some((o) => o.amount === '3.00' && o.revoked_at) && hist.some((o) => o.amount === '5.00' && !o.revoked_at), JSON.stringify(hist))
  ok('stripe/overrides/history-names-who-and-why', hist.every((o) => o.set_by === admin.user.id && o.reason.length > 0), JSON.stringify(hist))

  // Removing an override: the plan's dues are owed from the next renewal.
  // Nothing is charged now; the old money no longer covers a period then.
  const removed = await DELETE(duesPath(reduced.user.id), { token: admin.token })
  assertEq('stripe/overrides/remove-accepted', 200, removed.status, removed.text.slice(0, 200))
  assertEq('stripe/overrides/removed-owes-the-plan-dues', '10.00', removed.json?.data?.due_amount, removed.text.slice(0, 300))
  ok('stripe/overrides/removed-has-none-in-force', removed.json?.data?.in_force === null, removed.text.slice(0, 300))
  await assertMembership('stripe/overrides/removal-charges-nothing-now', reduced, { role: 'active', enrolled: true, balance: 0 })
  await cash(reduced.user.id, '5.00', admin.token)
  await setNextDue(reduced.user.id, yesterday, admin.token)
  await reconcile(admin.token)
  await assertMembership('stripe/overrides/old-rate-no-longer-covers-a-renewal', reduced, { role: 'historical', enrolled: false, balance: 5, nonNegative: true })

  // Removing an exemption: the member lapses at the next renewal they cannot pay.
  await DELETE(duesPath(exempted.user.id), { token: admin.token })
  await setNextDue(exempted.user.id, yesterday, admin.token)
  await reconcile(admin.token)
  await assertMembership('stripe/overrides/ended-exemption-lapses-unpaid', exempted, { role: 'historical', enrolled: false, balance: 0 })

  const auditOf = async (type) =>
    (await GET(`/api/admin/audit-logs?event_type=${type}&per_page=100`, { token: admin.token })).text
  // ---- M. Stripe prices map to plans (#273) --------------------------------
  const CONFIG_PRICE = 'price_e2e_membership' // [stripe].price_id in the stack config
  const tag = admin.username
  const pStudent = `price_student_${tag}`
  const pStudentOld = `price_student_old_${tag}`
  const pSupporter = `price_supporter_${tag}`
  const pUnknown = `price_unknown_${tag}`
  const setPrices = (planId, body) => PUT(`/api/admin/membership/plans/${planId}/prices`, { token: admin.token, body })
  const mkPlan = async (body) => (await POST('/api/admin/membership/plans', { token: admin.token, body })).json?.data ?? {}
  const lines = (price, quantity = 1) => ({ lines: { data: [{ price: { id: price }, quantity }] } })
  const countOf = (text, needle) => text.split(needle).length - 1
  const unresolved = async () => (await GET('/api/admin/audit-logs?event_type=membership_price_unresolved&per_page=100', { token: admin.token })).text
  const linkCustomer = (m, cus, metadata) =>
    webhook('checkout.session.completed', {
      id: `cs_m_${m.username}`,
      client_reference_id: m.user.id,
      customer: cus,
      subscription: `sub_m_${m.username}`,
      mode: 'subscription',
      ...(metadata ? { metadata } : {}),
    })

  // The default plan's checkout price is the configured one, with no row.
  const dfltPrices = (await plans()).find((p) => p.is_default) ?? {}
  assertEq('stripe/prices/default-sells-the-configured-price', CONFIG_PRICE, dfltPrices.checkout_price, JSON.stringify(dfltPrices))
  ok('stripe/prices/default-lists-it-as-from-config', (dfltPrices.prices ?? []).some((p) => p.price_id === CONFIG_PRICE && p.is_checkout && p.from_config), JSON.stringify(dfltPrices.prices))

  const student = await mkPlan({ name: `Student ${tag}`, due_amount: '6.00', due_period: 'monthly', lapsed_role: 'historical', offered: true })
  const supporterPlan = await mkPlan({ name: `Backer ${tag}`, due_amount: '2.00', due_period: 'monthly', member_role: 'historical', lapsed_role: 'guest', offered: true })
  const hidden = await mkPlan({ name: `Hidden ${tag}`, due_amount: '3.00', due_period: 'monthly', lapsed_role: 'historical', offered: false })
  const priceless = await mkPlan({ name: `Priceless ${tag}`, due_amount: '3.00', due_period: 'monthly', lapsed_role: 'historical', offered: true })
  assertEq('stripe/prices/a-new-plan-has-no-checkout-price', null, student.checkout_price, JSON.stringify(student))
  const studentPriced = await setPrices(student.id, { prices: [pStudent, pStudentOld], checkout_price: pStudent })
  assertEq('stripe/prices/set-accepted', 200, studentPriced.status, studentPriced.text.slice(0, 200))
  assertEq('stripe/prices/checkout-price-reported', pStudent, studentPriced.json?.data?.checkout_price, studentPriced.text.slice(0, 300))
  assertEq('stripe/prices/several-prices-one-plan', 2, (studentPriced.json?.data?.prices ?? []).length, studentPriced.text.slice(0, 300))
  assertEq('stripe/prices/supporter-set-accepted', 200, (await setPrices(supporterPlan.id, { prices: [pSupporter], checkout_price: pSupporter })).status)
  assertEq('stripe/prices/hidden-set-accepted', 200, (await setPrices(hidden.id, { prices: [`price_hidden_${tag}`], checkout_price: `price_hidden_${tag}` })).status)

  // What a plan's prices may not be.
  const refusePrices = async (name, planId, body, status) => {
    const res = await setPrices(planId, body)
    assertEq(`stripe/prices/refused/${name}`, status, res.status, res.text.slice(0, 200))
  }
  await refusePrices('a-price-another-plan-holds', supporterPlan.id, { prices: [pSupporter, pStudentOld] }, 409)
  await refusePrices('the-configured-price-on-another-plan', student.id, { prices: [CONFIG_PRICE] }, 409)
  await refusePrices('checkout-price-not-in-the-set', student.id, { prices: [pStudent], checkout_price: pStudentOld }, 400)
  await refusePrices('a-price-listed-twice', student.id, { prices: [pStudent, pStudent] }, 400)
  await refusePrices('default-checkout-price-set-here', dfltPrices.id, { prices: [`price_x_${tag}`], checkout_price: `price_x_${tag}` }, 400)
  const afterRefusals = (await plans()).find((p) => p.id === student.id) ?? {}
  assertEq('stripe/prices/refusals-left-the-set', 2, (afterRefusals.prices ?? []).length, JSON.stringify(afterRefusals.prices))
  assertEq('stripe/prices/refusals-left-the-supporter-set', 1, ((await plans()).find((p) => p.id === supporterPlan.id)?.prices ?? []).length)

  // Checkout takes a plan, and sells that plan's price.
  const buyerA = await account('stripe13')
  const buyerB = await account('stripe14')
  const checkoutFor = (m, planId) => POST('/api/stripe/checkout', { token: m.token, body: { mode: 'subscription', ...(planId ? { plan_id: planId } : {}) } })
  const lastCheckout = async () => (await sinkCheckouts()).at(-1) ?? {}
  assertEq('stripe/prices/plan-checkout-accepted', 200, (await checkoutFor(buyerA, student.id)).status)
  const soldA = await lastCheckout()
  assertEq('stripe/prices/plan-checkout-sells-the-plans-price', pStudent, soldA['line_items[0][price]'], JSON.stringify(soldA))
  assertEq('stripe/prices/plan-checkout-names-the-plan', student.id, soldA['metadata[plan_id]'], JSON.stringify(soldA))
  assertEq('stripe/prices/default-checkout-accepted', 200, (await checkoutFor(buyerB, null)).status)
  const soldB = await lastCheckout()
  assertEq('stripe/prices/default-checkout-sells-the-configured-price', CONFIG_PRICE, soldB['line_items[0][price]'], JSON.stringify(soldB))
  assertEq('stripe/prices/default-checkout-names-the-default-plan', dfltPrices.id, soldB['metadata[plan_id]'], JSON.stringify(soldB))
  const soldSoFar = (await sinkCheckouts()).length
  assertEq('stripe/prices/a-plan-not-offered-is-not-sold', 400, (await checkoutFor(buyerA, hidden.id)).status)
  assertEq('stripe/prices/a-plan-with-no-price-is-not-sold', 400, (await checkoutFor(buyerA, priceless.id)).status)
  assertEq('stripe/prices/an-unknown-plan-is-not-sold', 404, (await checkoutFor(buyerA, '00000000-0000-4000-8000-00000000dead')).status)
  assertEq('stripe/prices/refused-checkouts-reached-stripe-not-at-all', soldSoFar, (await sinkCheckouts()).length)
  // An admin may put a member on a plan that is not offered; they can then
  // subscribe to their own plan.
  await setPlan(buyerA.user.id, hidden.id)
  assertEq('stripe/prices/own-unoffered-plan-is-sold', 200, (await checkoutFor(buyerA, null)).status)
  assertEq('stripe/prices/own-plan-checkout-sells-its-price', `price_hidden_${tag}`, (await lastCheckout())['line_items[0][price]'])
  await setPlan(buyerA.user.id, null)

  // Two members, two plans: completion puts each on the plan it sold, and
  // each is enrolled by that plan's dues.
  const cusBuyA = `cus_m_${buyerA.username}`
  const cusBuyB = `cus_m_${buyerB.username}`
  await linkCustomer(buyerA, cusBuyA, { plan_id: student.id })
  await linkCustomer(buyerB, cusBuyB, { plan_id: dfltPrices.id })
  assertEq('stripe/prices/completion-puts-the-buyer-on-the-plan', `Student ${tag}`, (await view(buyerA.token)).plan_name)
  assertEq('stripe/prices/the-other-buyer-is-on-the-default', 'CSS E2E Membership', (await view(buyerB.token)).plan_name)
  await webhook('invoice.paid', { id: `in_m_a1_${tag}`, customer: cusBuyA, amount_paid: 600, ...lines(pStudent) })
  await webhook('invoice.paid', { id: `in_m_b1_${tag}`, customer: cusBuyB, amount_paid: DUES_CENTS, ...lines(CONFIG_PRICE) })
  await assertMembership('stripe/prices/plan-dues-enrol-the-plan-buyer', buyerA, { role: 'active', enrolled: true, balance: 0 })
  await assertMembership('stripe/prices/default-dues-enrol-the-default-buyer', buyerB, { role: 'active', enrolled: true, balance: 0 })

  // A member who changes price in Stripe is on that price's plan, with its
  // tier, after the webhook. An older price of a plan means the same plan.
  await webhook('customer.subscription.updated', { id: `sub_m_${buyerB.username}`, customer: cusBuyB, status: 'active', items: { data: [{ price: { id: pStudentOld }, quantity: 1 }] } })
  assertEq('stripe/prices/subscription-change-moves-the-plan', `Student ${tag}`, (await view(buyerB.token)).plan_name)
  await webhook('customer.subscription.updated', { id: `sub_m_${buyerB.username}`, customer: cusBuyB, status: 'active', items: { data: [{ price: { id: pSupporter }, quantity: 1 }] } })
  assertEq('stripe/prices/a-second-change-moves-it-again', `Backer ${tag}`, (await view(buyerB.token)).plan_name)
  await assertMembership('stripe/prices/and-brings-the-new-plans-tier', buyerB, { role: 'historical', enrolled: true, balance: 0 })
  // A subscription that has ended says nothing about the plan.
  await webhook('customer.subscription.updated', { id: `sub_m_${buyerB.username}`, customer: cusBuyB, status: 'canceled', items: { data: [{ price: { id: CONFIG_PRICE }, quantity: 1 }] } })
  assertEq('stripe/prices/an-ended-subscription-moves-nobody', `Backer ${tag}`, (await view(buyerB.token)).plan_name)

  // The same, by the poll alone: the webhook is withheld and the invoice
  // exists only in Stripe.
  await sinkPaidInvoice(cusBuyA, `in_m_a2_${tag}`, 200, pSupporter)
  assertEq('stripe/prices/before-the-poll-still-on-the-old-plan', `Student ${tag}`, (await view(buyerA.token)).plan_name)
  await reconcile(admin.token)
  assertEq('stripe/prices/the-poll-alone-moves-the-plan', `Backer ${tag}`, (await view(buyerA.token)).plan_name)
  await assertMembership('stripe/prices/the-poll-alone-brings-the-tier', buyerA, { role: 'historical', enrolled: true, balance: 2 })
  // The poll lists that invoice again every cycle. It is in the ledger now,
  // so it moves nobody: an admin's later decision stands.
  await setPlan(buyerA.user.id, student.id)
  await reconcile(admin.token)
  assertEq('stripe/prices/a-relisted-invoice-moves-nobody-back', `Student ${tag}`, (await view(buyerA.token)).plan_name)

  // A price no plan claims is never guessed: credited, plan untouched, and
  // exactly one alert, however often the payment is seen.
  const stranger = await account('stripe15')
  const cusS = `cus_m_${stranger.username}`
  await linkCustomer(stranger, cusS)
  assertEq('stripe/prices/no-alert-before-the-payment', 0, countOf(await unresolved(), pUnknown))
  const strangePaid = await webhook('invoice.paid', { id: `in_m_s1_${tag}`, customer: cusS, amount_paid: DUES_CENTS, ...lines(pUnknown) })
  assertEq('stripe/prices/unknown-price-payment-accepted', 200, strangePaid.status)
  await assertMembership('stripe/prices/unknown-price-is-still-credited', stranger, { role: 'active', enrolled: true, balance: 0 })
  assertEq('stripe/prices/unknown-price-changes-no-plan', 'CSS E2E Membership', (await view(stranger.token)).plan_name)
  assertEq('stripe/prices/unknown-price-raises-one-alert', 1, countOf(await unresolved(), pUnknown))
  await webhook('invoice.paid', { id: `in_m_s1_${tag}`, customer: cusS, amount_paid: DUES_CENTS, ...lines(pUnknown) })
  await sinkPaidInvoice(cusS, `in_m_s1_${tag}`, DUES_CENTS, pUnknown)
  await reconcile(admin.token)
  assertEq('stripe/prices/redelivery-and-poll-raise-no-second', 1, countOf(await unresolved(), pUnknown))
  ok('stripe/prices/the-alert-names-the-customer', (await unresolved()).includes(cusS), 'no unresolved-price record names the customer')
  const feed = await GET('/api/alerts?acknowledged=false&per_page=200', { token: admin.token })
  ok('stripe/prices/it-is-in-the-alert-feed', feed.text.includes(pUnknown), 'the alert feed does not carry the unresolved price')

  // A quantity other than one is not the plan's dues. Unresolved without an
  // amount override; in order with one (a pay-what-you-choose subscriber).
  const chooser = await account('stripe16')
  const cusC = `cus_m_${chooser.username}`
  await linkCustomer(chooser, cusC)
  await webhook('customer.subscription.updated', { id: `sub_m_${chooser.username}`, customer: cusC, status: 'active', items: { data: [{ price: { id: pStudent }, quantity: 25 }] } })
  assertEq('stripe/prices/quantity-without-an-override-raises-one-alert', 1, countOf(await unresolved(), cusC))
  assertEq('stripe/prices/and-moves-no-plan', 'CSS E2E Membership', (await view(chooser.token)).plan_name)
  await setOverride(chooser.user.id, { kind: 'amount', amount: '25.00', reason: 'pay what you choose' })
  await webhook('customer.subscription.updated', { id: `sub_m_${chooser.username}`, customer: cusC, status: 'active', items: { data: [{ price: { id: pStudent }, quantity: 25 }] } })
  assertEq('stripe/prices/quantity-with-an-override-raises-no-more', 1, countOf(await unresolved(), cusC))
  assertEq('stripe/prices/and-is-on-the-prices-plan', `Student ${tag}`, (await view(chooser.token)).plan_name)

  // An invoice that names no price says nothing about the plan, as before.
  await webhook('invoice.paid', { id: `in_m_c1_${tag}`, customer: cusC, amount_paid: 2500 })
  assertEq('stripe/prices/an-invoice-with-no-price-moves-nobody', `Student ${tag}`, (await view(chooser.token)).plan_name)
  assertEq('stripe/prices/and-raises-nothing', 1, countOf(await unresolved(), cusC))
  ok('stripe/prices/price-moves-are-audited-with-their-source', /"source":\s*"subscription"/.test(await auditOf('membership_plan_assigned')) && /"source":\s*"reconcile"/.test(await auditOf('membership_plan_assigned')), 'no plan assignment records a Stripe source')

  // ---- N. standing by plan, and a member's summary (#274) -------------------
  // A plan of its own, so the counts are this section's and nobody else's:
  // one paying member, one exempt, one on a reduced rate who then lapses, and
  // one who was put on the plan and never joined.
  const census = await mkPlan({ name: `Census ${tag}`, due_amount: '4.00', due_period: 'monthly', lapsed_role: 'historical' })
  const censusRow = async () => (await plans()).find((p) => p.id === census.id) ?? {}
  const counts = (p) => ({ good: p.enrolled, lapsed: p.lapsed, exempt: p.exempt, overridden: p.overridden, assigned: p.assigned })
  assertEq('stripe/standing/an-empty-plan-counts-nobody', JSON.stringify({ good: 0, lapsed: 0, exempt: 0, overridden: 0, assigned: 0 }), JSON.stringify(counts(await censusRow())))
  const payer = await account('stripe17')
  const freed = await account('stripe18')
  const cutRate = await account('stripe19')
  const neverJoined = await account('stripe20')
  for (const m of [payer, freed, cutRate, neverJoined]) await setPlan(m.user.id, census.id)
  await cash(payer.user.id, '4.00', admin.token)
  await setOverride(freed.user.id, { kind: 'exempt', reason: 'census exempt' })
  await setOverride(cutRate.user.id, { kind: 'amount', amount: '1.00', reason: 'census reduced' })
  await cash(cutRate.user.id, '1.00', admin.token)
  assertEq('stripe/standing/counts-while-all-three-are-enrolled', JSON.stringify({ good: 3, lapsed: 0, exempt: 1, overridden: 1, assigned: 4 }), JSON.stringify(counts(await censusRow())))
  // The reduced-rate member's renewal falls due with nothing on account.
  await setNextDue(cutRate.user.id, yesterday, admin.token)
  await reconcile(admin.token)
  assertEq('stripe/standing/a-lapse-moves-one-from-good-to-lapsed', JSON.stringify({ good: 2, lapsed: 1, exempt: 1, overridden: 1, assigned: 4 }), JSON.stringify(counts(await censusRow())))
  // Someone who never joined is on the plan and is not lapsed.
  await assertMembership('stripe/standing/the-one-who-never-joined-is-not-enrolled', neverJoined, { role: 'guest', enrolled: false, balance: 0 })

  // The admin's summary of one member: plan, standing, what they owe, balance.
  const summary = await duesOf(payer.user.id)
  assertEq('stripe/standing/summary-names-the-plan', `Census ${tag}`, summary.plan_name, JSON.stringify(summary))
  assertEq('stripe/standing/summary-names-the-plan-id', census.id, summary.plan_id, JSON.stringify(summary))
  assertEq('stripe/standing/summary-says-enrolled', true, summary.enrolled, JSON.stringify(summary))
  ok('stripe/standing/summary-gives-the-next-due-date', new Date(summary.next_due_at).getTime() > Date.now(), JSON.stringify(summary))
  assertEq('stripe/standing/summary-gives-the-balance', '0.00', summary.balance, JSON.stringify(summary))
  const lapsedSummary = await duesOf(cutRate.user.id)
  assertEq('stripe/standing/a-lapsed-member-is-not-enrolled', false, lapsedSummary.enrolled, JSON.stringify(lapsedSummary))
  assertEq('stripe/standing/and-has-no-next-due-date', null, lapsedSummary.next_due_at, JSON.stringify(lapsedSummary))
  // The summary after an exemption is set reports the enrolment it caused.
  const lateExempt = await setOverride(neverJoined.user.id, { kind: 'exempt', reason: 'census late exempt' })
  assertEq('stripe/standing/setting-an-exemption-reports-the-enrolment', true, lateExempt.json?.data?.enrolled, lateExempt.text.slice(0, 300))

  // ---- O. the plans a member is shown (#275) ---------------------------------
  // From section M: `student` and `supporterPlan` are offered and priced;
  // `hidden` is priced but not offered; `priceless` is offered but has no
  // price. A member sees their own plan and the ones they could take up.
  const browser = await account('stripe21')
  const memberPlans = async (m) => (await GET('/api/membership/plans', { token: m.token })).json?.data ?? []
  const seen = await memberPlans(browser)
  const seenIds = seen.map((p) => p.id)
  ok('stripe/member-plans/sees-their-own-default-plan', seen.some((p) => p.id === dfltPrices.id && p.mine && p.can_subscribe), JSON.stringify(seen))
  ok('stripe/member-plans/sees-an-offered-priced-plan', seenIds.includes(student.id) && seenIds.includes(supporterPlan.id), JSON.stringify(seenIds))
  ok('stripe/member-plans/does-not-see-a-plan-that-is-not-offered', !seenIds.includes(hidden.id), JSON.stringify(seenIds))
  ok('stripe/member-plans/does-not-see-a-plan-with-no-price', !seenIds.includes(priceless.id), JSON.stringify(seenIds))
  assertEq('stripe/member-plans/exactly-one-is-theirs', 1, seen.filter((p) => p.mine).length, JSON.stringify(seen))
  const seenStudent = seen.find((p) => p.id === student.id) ?? {}
  assertEq('stripe/member-plans/shows-the-plans-dues', '6.00 monthly', `${seenStudent.due_amount} ${seenStudent.due_period}`, JSON.stringify(seenStudent))
  ok('stripe/member-plans/shows-no-member-counts-or-prices', seen.every((p) => !('enrolled' in p) && !('prices' in p) && !('checkout_price' in p)), JSON.stringify(seen[0]))

  // Put on the plan that is not offered, they see it -- as theirs -- and
  // nobody else does.
  await setPlan(browser.user.id, hidden.id)
  const seenOnHidden = await memberPlans(browser)
  ok('stripe/member-plans/a-member-on-an-unoffered-plan-sees-their-own', seenOnHidden.some((p) => p.id === hidden.id && p.mine), JSON.stringify(seenOnHidden))
  ok('stripe/member-plans/and-the-default-is-no-longer-theirs', seenOnHidden.some((p) => p.id === dfltPrices.id && !p.mine), JSON.stringify(seenOnHidden))
  ok('stripe/member-plans/another-member-still-does-not', !(await memberPlans(control)).some((p) => p.id === hidden.id))
  // On a plan with no price: theirs to see, and not subscribable.
  await setPlan(browser.user.id, priceless.id)
  const seenOnPriceless = (await memberPlans(browser)).find((p) => p.id === priceless.id) ?? {}
  ok('stripe/member-plans/own-plan-with-no-price-is-shown-not-sold', seenOnPriceless.mine === true && seenOnPriceless.can_subscribe === false, JSON.stringify(seenOnPriceless))
  // An archived plan leaves the list for everyone not on it.
  await POST(`/api/admin/membership/plans/${supporterPlan.id}/archive`, { token: admin.token, body: { archived: true } })
  ok('stripe/member-plans/an-archived-plan-is-no-longer-offered', !(await memberPlans(control)).some((p) => p.id === supporterPlan.id))
  await POST(`/api/admin/membership/plans/${supporterPlan.id}/archive`, { token: admin.token, body: { archived: false } })
  // The member's own view names their plan and its period.
  const ownView = await view(browser.token)
  assertEq('stripe/member-plans/own-view-names-the-plan-id', priceless.id, ownView.plan_id, JSON.stringify(ownView))
  assertEq('stripe/member-plans/own-view-names-the-period', 'monthly', ownView.due_period, JSON.stringify(ownView))

  // ---- P. a plan's extra roles, taken back exactly (#271) ------------------
  // A plan may grant roles besides its tier. The module grants them while a
  // member is enrolled and takes back exactly what it gave: a role an
  // administrator also gave by hand survives a lapse and a change of plan.
  const xPayer = await account('stripe22')
  const handHeld = await account('stripe23')
  const mover = await account('stripe24')
  const xtag = xPayer.username
  const mkRole = async (name) =>
    (await POST('/api/admin/rbac/roles', { token: admin.token, body: { name, description: 'e2e plan extra role', level: 0 } })).json?.data?.id
  const [woodName, storeName, keyName, handName] = ['wood', 'store', 'key', 'hand'].map((n) => `${n}_${xtag}`)
  const [wood, store, keyRole, handRole] = await Promise.all([woodName, storeName, keyName, handName].map(mkRole))
  ok('stripe/extras/roles-created', [wood, store, keyRole, handRole].every((id) => typeof id === 'string'), 'a role was not created')
  const rbacRoles = (await GET('/api/admin/rbac', { token: admin.token })).json?.data?.roles ?? []
  const staffId = rbacRoles.find((r) => r.name === 'staff')?.id
  await PUT(`/api/admin/rbac/roles/${keyRole}/inheritance`, { token: admin.token, body: { inherits: [staffId] } })

  const heldRoles = async (u) => (await GET(`/api/admin/users/${u.user.id}/roles`, { token: admin.token })).json?.data ?? []
  const holding = async (u, name) => (await heldRoles(u)).find((r) => r.name === name) ?? null
  const extrasOf = async (u) => (await heldRoles(u)).map((r) => r.name).filter((n) => n.endsWith(`_${xtag}`)).sort()
  const setRoles = (planId, roles) => PUT(`/api/admin/membership/plans/${planId}/roles`, { token: admin.token, body: { roles } })
  const giveByHand = (u, roleId) => POST(`/api/admin/users/${u.user.id}/roles`, { token: admin.token, body: { role_id: roleId } })
  const mkExtraPlan = async (name) =>
    (await POST('/api/admin/membership/plans', {
      token: admin.token,
      body: { name: `${name} ${xtag}`, due_amount: '3.00', due_period: 'monthly', member_role: 'active', lapsed_role: 'historical' },
    })).json?.data ?? {}
  const woodPlan = await mkExtraPlan('Wood shop')
  const storePlan = await mkExtraPlan('Storage')

  // What a plan may name is checked when it is saved.
  const named = await setRoles(woodPlan.id, [woodName])
  assertEq('stripe/extras/plan-roles-accepted', 200, named.status, named.text.slice(0, 200))
  assertEq('stripe/extras/plan-reports-its-roles', JSON.stringify([woodName]), JSON.stringify(named.json?.data?.extra_roles), named.text.slice(0, 300))
  const viaStaff = await setRoles(woodPlan.id, [keyName])
  assertEq('stripe/extras/role-reaching-staff-refused', 400, viaStaff.status, viaStaff.text.slice(0, 200))
  ok('stripe/extras/refusal-names-the-permission', /staff\.access/.test(viaStaff.text), viaStaff.text.slice(0, 200))
  assertEq('stripe/extras/tier-as-extra-refused', 400, (await setRoles(woodPlan.id, ['active'])).status)
  assertEq('stripe/extras/unknown-role-refused', 400, (await setRoles(woodPlan.id, [`nosuch_${xtag}`])).status)
  const xAfterRefusals = (await plans()).find((p) => p.id === woodPlan.id) ?? {}
  assertEq('stripe/extras/refusals-changed-nothing', JSON.stringify([woodName]), JSON.stringify(xAfterRefusals.extra_roles))
  assertEq('stripe/extras/second-plan-roles-accepted', 200, (await setRoles(storePlan.id, [storeName])).status)

  // Payment grants the plan's role, marked as the plan's.
  await setPlan(xPayer.user.id, woodPlan.id)
  ok('stripe/extras/payer-starts-without-it', (await holding(xPayer, woodName)) === null)
  await cash(xPayer.user.id, '3.00', admin.token)
  const xPaid = await holding(xPayer, woodName)
  ok('stripe/extras/payment-grants-the-plans-role', xPaid?.by_plan === true && xPaid?.by_hand === false, JSON.stringify(xPaid))
  // An administrator cannot take back what the plan gave.
  const handRemove = await DELETE(`/api/admin/users/${xPayer.user.id}/roles/${wood}`, { token: admin.token })
  assertEq('stripe/extras/plan-role-not-removable-by-hand', 409, handRemove.status, handRemove.text.slice(0, 200))
  ok('stripe/extras/and-it-is-still-held', (await holding(xPayer, woodName))?.by_plan === true)

  // The same role given by hand as well survives a lapse; the plan's alone does not.
  await giveByHand(handHeld, wood)
  await setPlan(handHeld.user.id, woodPlan.id)
  await cash(handHeld.user.id, '3.00', admin.token)
  const both = await holding(handHeld, woodName)
  ok('stripe/extras/held-both-ways', both?.by_hand === true && both?.by_plan === true, JSON.stringify(both))
  await setNextDue(xPayer.user.id, yesterday, admin.token)
  await setNextDue(handHeld.user.id, yesterday, admin.token)
  await reconcile(admin.token)
  await assertMembership('stripe/extras/payer-lapsed', xPayer, { role: 'historical', enrolled: false, balance: 0 })
  ok('stripe/extras/lapse-takes-the-plans-role', (await holding(xPayer, woodName)) === null, JSON.stringify(await heldRoles(xPayer)))
  const kept = await holding(handHeld, woodName)
  ok('stripe/extras/lapse-leaves-the-hand-given-role', kept?.by_hand === true && kept?.by_plan === false, JSON.stringify(kept))

  // A change of plan leaves the new plan's roles and the hand-given ones, nothing else.
  await giveByHand(mover, handRole)
  await setPlan(mover.user.id, woodPlan.id)
  await cash(mover.user.id, '3.00', admin.token)
  assertEq('stripe/extras/mover-on-the-first-plan', JSON.stringify([handName, woodName].sort()), JSON.stringify(await extrasOf(mover)))
  await setPlan(mover.user.id, storePlan.id)
  assertEq('stripe/extras/plan-change-swaps-the-plans-roles', JSON.stringify([handName, storeName].sort()), JSON.stringify(await extrasOf(mover)))

  // An edit to a plan's roles reaches its members at the next cycle.
  await setRoles(storePlan.id, [storeName, woodName])
  ok('stripe/extras/edit-waits-for-the-cycle', (await holding(mover, woodName)) === null)
  await reconcile(admin.token)
  ok('stripe/extras/cycle-applies-the-edit', (await holding(mover, woodName))?.by_plan === true, JSON.stringify(await heldRoles(mover)))

  // A role that becomes too powerful after it was named is refused at the
  // cycle (the same pass runs at boot), taken back, and reported.
  await PUT(`/api/admin/rbac/roles/${store}/permissions`, { token: admin.token, body: { permissions: ['admin.access'] } })
  await reconcile(admin.token)
  ok('stripe/extras/a-role-grown-too-powerful-is-taken-back', (await holding(mover, storeName)) === null, JSON.stringify(await heldRoles(mover)))
  ok('stripe/extras/the-other-plan-role-stays', (await holding(mover, woodName))?.by_plan === true)
  ok('stripe/extras/the-refusal-is-reported', (await auditOf('membership_plan_role_refused')).includes(storeName), 'no membership_plan_role_refused record names the role')
  assertEq('stripe/extras/and-it-cannot-be-named-again', 400, (await setRoles(storePlan.id, [storeName])).status)
  await PUT(`/api/admin/rbac/roles/${store}/permissions`, { token: admin.token, body: { permissions: [] } })
  ok('stripe/extras/grants-are-audited', (await auditOf('membership_plan_roles_granted')).includes(xPayer.user.id), 'no membership_plan_roles_granted record names the xPayer')
  ok('stripe/extras/removals-are-audited', (await auditOf('membership_plan_roles_removed')).includes(xPayer.user.id), 'no membership_plan_roles_removed record names the xPayer')

  // Both kinds of change are on the record. An audit write that the database
  // refuses fails silently, so the record is read back rather than assumed.
  ok('stripe/plans/plan-changes-are-audited', (await auditOf('membership_plan_changed')).includes(plan.id), 'no membership_plan_changed record names the plan')
  ok('stripe/tiers/a-tier-edit-names-who-it-moved', (await auditOf('membership_plan_changed')).includes(supporter.user.id), 'no membership_plan_changed record names the supporter')
  ok('stripe/overrides/setting-one-is-audited', (await auditOf('membership_dues_override_set')).includes(exempted.user.id), 'no membership_dues_override_set record names the exempt member')
  ok('stripe/overrides/removing-one-is-audited', (await auditOf('membership_dues_override_removed')).includes(exempted.user.id), 'no membership_dues_override_removed record names the exempt member')
  ok('stripe/plans/assignments-are-audited', (await auditOf('membership_plan_assigned')).includes(planMember.user.id), 'no membership_plan_assigned record names the member')
})
