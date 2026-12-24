// Tier 2: MembershipPlans (#274).
//
// The admin's plan list and editor. What is under test: each plan's members
// by standing are shown as the API reports them; creating a plan posts its
// terms and then its Stripe prices; the default plan sends only what it may
// change; and a change that reaches enrolled members says how many and takes a
// second press.
//
// What this does NOT prove: that the server counts standing correctly, or that
// a saved plan charges what it says. The unit tests of `plan_standing` and the
// e2e stripe stage carry those.

import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'

const api = vi.hoisted(() => ({
  listPlans: vi.fn(),
  createPlan: vi.fn(),
  updatePlan: vi.fn(),
  archivePlan: vi.fn(),
  deletePlan: vi.fn(),
  setPlanPrices: vi.fn(),
  setPlanRoles: vi.fn(),
}))
const rbac = vi.hoisted(() => ({ config: vi.fn() }))
// #301: the plan form's tier menus are the server's tiers.
const roles = vi.hoisted(() => ({ tiers: vi.fn() }))
vi.mock('@/utils/api', () => ({ membershipAdminApi: api, rbacApi: rbac, rolesApi: roles }))
import { createPinia, setActivePinia } from 'pinia'

import MembershipPlans from '@/components/MembershipPlans.vue'

const ok = <T>(data: T) => Promise.resolve({ success: true, data })
const fail = (error: string) => Promise.resolve({ success: false, error })

function plan(over: Record<string, unknown> = {}) {
  return {
    id: 'p-student',
    name: 'Student',
    description: '',
    due_amount: '6.00',
    due_period: 'monthly',
    member_role: 'active',
    lapsed_role: 'historical',
    offered: true,
    is_default: false,
    archived: false,
    enrolled: 3,
    assigned: 4,
    lapsed: 2,
    exempt: 1,
    overridden: 5,
    prices: [{ price_id: 'price_student', is_checkout: true, from_config: false }],
    checkout_price: 'price_student',
    extra_roles: [] as string[],
    ...over,
  }
}
const dflt = () =>
  plan({
    id: 'p-default',
    name: 'Full membership',
    due_amount: '75.00',
    is_default: true,
    enrolled: 40,
    assigned: 0,
    lapsed: 7,
    exempt: 0,
    overridden: 0,
    prices: [{ price_id: 'price_full', is_checkout: true, from_config: true }],
    checkout_price: 'price_full',
  })

/** The seed's tiers as `GET /api/roles/tiers` sends them (#301). */
const SEED_TIERS = [
  { name: 'guest', display_name: null, level: 10, member: false, staff: false, admin: false },
  { name: 'historical', display_name: null, level: 20, member: false, staff: false, admin: false },
  { name: 'active', display_name: null, level: 30, member: true, staff: false, admin: false },
  { name: 'staff', display_name: null, level: 40, member: true, staff: true, admin: false },
  { name: 'admin', display_name: null, level: 50, member: true, staff: true, admin: true },
]

beforeEach(() => {
  vi.clearAllMocks()
  setActivePinia(createPinia())
  roles.tiers.mockReturnValue(ok(SEED_TIERS))
  api.listPlans.mockReturnValue(ok([dflt(), plan()]))
  api.createPlan.mockReturnValue(ok(plan({ id: 'p-new', name: 'Supporter' })))
  api.updatePlan.mockReturnValue(ok(plan()))
  api.setPlanPrices.mockReturnValue(ok(plan()))
  api.archivePlan.mockReturnValue(ok(plan({ archived: true })))
  api.deletePlan.mockReturnValue(ok(undefined))
  api.setPlanRoles.mockReturnValue(ok(plan()))
  // The catalog holds the tiers and two other roles; only the others may be
  // a plan's extra roles.
  rbac.config.mockReturnValue(
    ok({
      roles: ['guest', 'historical', 'active', 'staff', 'admin', 'wood-shop', 'storage'].map(
        (name) => ({ id: `r-${name}`, name })
      ),
    })
  )
})

async function mounted() {
  const w = mount(MembershipPlans)
  await flushPromises()
  return w
}

describe('MembershipPlans', () => {
  it('shows each plan with its members by standing', async () => {
    const w = await mounted()
    const row = w.find('[data-plan-id="p-student"]')
    expect(row.text()).toContain('Student')
    expect(row.find('.plan-dues').text()).toBe('6.00 a month')
    // Four different numbers, so a column wired to the wrong field shows.
    expect(row.find('.plan-good').text()).toBe('3')
    expect(row.find('.plan-lapsed').text()).toBe('2')
    expect(row.find('.plan-exempt').text()).toBe('1')
    expect(row.find('.plan-overridden').text()).toBe('5')
    expect(w.find('[data-plan-id="p-default"]').find('.plan-lapsed').text()).toBe('7')
  })

  it('never offers to archive or delete the default plan', async () => {
    const w = await mounted()
    const row = w.find('[data-plan-id="p-default"]')
    expect(row.find('.archive-plan').exists()).toBe(false)
    expect(row.find('.delete-plan').exists()).toBe(false)
    // And a plan with anyone on it is not offered for deletion either.
    expect(w.find('[data-plan-id="p-student"]').find('.delete-plan').exists()).toBe(false)
    expect(w.find('[data-plan-id="p-student"]').find('.archive-plan').exists()).toBe(true)
  })

  // #301: what the tier menus offer is the server's tiers, filtered by what
  // they carry -- never staff or admin, never above the member tier -- and a
  // new plan starts on the member tier lapsing to the one below.
  it('offers only tiers billing may give, and lapses only below the choice', async () => {
    roles.tiers.mockReturnValue(
      ok([
        ...SEED_TIERS,
        // Above the member tier with no staff permission: still not billable.
        {
          name: 'patron',
          display_name: 'Patron',
          level: 35,
          member: true,
          staff: false,
          admin: false,
        },
      ])
    )
    const w = await mounted()
    await w.find('.new-plan').trigger('click')
    const values = (sel: string) =>
      w
        .find(sel)
        .findAll('option')
        .map((o) => o.attributes('value'))
    expect(values('.plan-member-role')).toEqual(['guest', 'historical', 'active'])
    expect((w.find('.plan-member-role').element as HTMLSelectElement).value).toBe('active')
    expect(values('.plan-lapsed-role')).toEqual(['historical', 'guest'])
    expect((w.find('.plan-lapsed-role').element as HTMLSelectElement).value).toBe('historical')

    await w.find('.plan-member-role').setValue('historical')
    expect(values('.plan-lapsed-role')).toEqual(['guest'])
  })

  it('creates a plan, then records its Stripe prices', async () => {
    const w = await mounted()
    await w.find('.new-plan').trigger('click')
    await w.find('.plan-name').setValue('  Supporter ')
    await w.find('.plan-amount').setValue('2.00')
    await w.find('.plan-member-role').setValue('historical')
    await w.find('.plan-lapsed-role').setValue('guest')
    await w.find('.plan-prices').setValue('price_a\n\n  price_b  ')
    await w.find('.plan-checkout-price').setValue('price_b')
    await w.find('.save-plan').trigger('click')
    await flushPromises()

    expect(api.createPlan).toHaveBeenCalledWith({
      name: 'Supporter',
      description: '',
      due_amount: '2.00',
      due_period: 'monthly',
      member_role: 'historical',
      lapsed_role: 'guest',
      offered: false,
    })
    // The prices go to the plan the create returned, blank lines dropped.
    expect(api.setPlanPrices).toHaveBeenCalledWith('p-new', ['price_a', 'price_b'], 'price_b')
    expect(api.updatePlan).not.toHaveBeenCalled()
  })

  it('creates a plan with no prices without touching prices', async () => {
    const w = await mounted()
    await w.find('.new-plan').trigger('click')
    await w.find('.plan-name').setValue('Cash only')
    await w.find('.plan-amount').setValue('5.00')
    await w.find('.save-plan').trigger('click')
    await flushPromises()
    expect(api.createPlan).toHaveBeenCalledTimes(1)
    expect(api.setPlanPrices).not.toHaveBeenCalled()
  })

  it('says how many members a change of dues reaches, and waits for a second press', async () => {
    const w = await mounted()
    await w.find('[data-plan-id="p-student"] .edit-plan').trigger('click')
    // Nothing changed yet: nothing to warn about.
    expect(w.find('[data-testid="plan-affects"]').exists()).toBe(false)

    await w.find('.plan-amount').setValue('9.00')
    const warning = w.find('[data-testid="plan-affects"]')
    expect(warning.text()).toContain('3 enrolled members')
    expect(warning.text()).toContain('next renewal')

    await w.find('.save-plan').trigger('click')
    await flushPromises()
    expect(api.updatePlan).not.toHaveBeenCalled()

    await w.find('.save-plan').trigger('click')
    await flushPromises()
    expect(api.updatePlan).toHaveBeenCalledTimes(1)
    const [planId, body] = api.updatePlan.mock.calls[0] as [string, { due_amount: string }]
    expect(planId).toBe('p-student')
    expect(body.due_amount).toBe('9.00')
    // The prices were not edited, so they are not rewritten; nor the roles.
    expect(api.setPlanPrices).not.toHaveBeenCalled()
    expect(api.setPlanRoles).not.toHaveBeenCalled()
  })

  it('warns that a tier change moves members at once', async () => {
    const w = await mounted()
    await w.find('[data-plan-id="p-student"] .edit-plan').trigger('click')
    await w.find('.plan-member-role').setValue('historical')
    expect(w.find('[data-testid="plan-affects"]').text()).toContain('their tier, at once')
  })

  it('saves a change that reaches nobody in one press', async () => {
    api.listPlans.mockReturnValue(ok([dflt(), plan({ enrolled: 0 })]))
    const w = await mounted()
    await w.find('[data-plan-id="p-student"] .edit-plan').trigger('click')
    await w.find('.plan-amount').setValue('9.00')
    expect(w.find('[data-testid="plan-affects"]').exists()).toBe(false)
    await w.find('.save-plan').trigger('click')
    await flushPromises()
    expect(api.updatePlan).toHaveBeenCalledTimes(1)
  })

  it('sends only what the default plan may change', async () => {
    const w = await mounted()
    await w.find('[data-plan-id="p-default"] .edit-plan').trigger('click')
    // Its terms are the configuration's: there is no field to type them into.
    expect(w.find('.plan-amount').exists()).toBe(false)
    expect(w.find('.plan-checkout-price').exists()).toBe(false)
    // The configured price is not offered for editing as a row.
    expect((w.find('.plan-prices').element as HTMLTextAreaElement).value).toBe('')

    await w.find('.plan-offered').setValue(false)
    await w.find('.plan-prices').setValue('price_full_old')
    await w.find('.save-plan').trigger('click')
    await flushPromises()
    expect(api.updatePlan).toHaveBeenCalledWith('p-default', { offered: false })
    expect(api.setPlanPrices).toHaveBeenCalledWith('p-default', ['price_full_old'], null)
  })

  it('says so when the plan saved but its prices did not', async () => {
    api.setPlanPrices.mockReturnValue(fail('price price_x already belongs to another plan'))
    api.listPlans.mockReturnValue(ok([dflt(), plan({ enrolled: 0 })]))
    const w = await mounted()
    await w.find('[data-plan-id="p-student"] .edit-plan').trigger('click')
    await w.find('.plan-prices').setValue('price_student\nprice_x')
    await w.find('.save-plan').trigger('click')
    await flushPromises()
    const alert = w.find('[role="alert"]')
    expect(alert.text()).toContain('was saved, but its Stripe prices were not')
    expect(alert.text()).toContain('already belongs to another plan')
  })

  it('archives and restores through the API', async () => {
    const w = await mounted()
    await w.find('[data-plan-id="p-student"] .archive-plan').trigger('click')
    await flushPromises()
    expect(api.archivePlan).toHaveBeenCalledWith('p-student', true)
  })

  it('shows what the server refused', async () => {
    api.createPlan.mockReturnValue(fail('due_amount must be greater than zero'))
    const w = await mounted()
    await w.find('.new-plan').trigger('click')
    await w.find('.plan-name').setValue('Free')
    await w.find('.plan-amount').setValue('0')
    await w.find('.save-plan').trigger('click')
    await flushPromises()
    expect(w.find('[role="alert"]').text()).toContain('greater than zero')
    expect(api.setPlanPrices).not.toHaveBeenCalled()
  })

  describe('extra roles (#271)', () => {
    it('shows the roles a plan grants beside its tier', async () => {
      api.listPlans.mockReturnValue(ok([dflt(), plan({ extra_roles: ['storage', 'wood-shop'] })]))
      const w = await mounted()
      expect(w.find('[data-plan-id="p-student"] .plan-extra-roles').text()).toBe(
        'plus storage, wood-shop'
      )
      expect(w.find('[data-plan-id="p-default"] .plan-extra-roles').exists()).toBe(false)
    })

    it('offers every role but the tiers', async () => {
      const w = await mounted()
      await w.find('[data-plan-id="p-student"] .edit-plan').trigger('click')
      const offered = w.findAll('.plan-extra-role').map((c) => c.attributes('data-role'))
      expect(offered).toEqual(['storage', 'wood-shop'])
    })

    it('says a role change reaches members at the next cycle, then saves the roles', async () => {
      const w = await mounted()
      await w.find('[data-plan-id="p-student"] .edit-plan').trigger('click')
      await w.find('.plan-extra-role[data-role="wood-shop"]').setValue(true)
      const warning = w.find('[data-testid="plan-affects"]')
      expect(warning.text()).toContain('3 enrolled members')
      expect(warning.text()).toContain('their extra roles, at the next cycle')

      await w.find('.save-plan').trigger('click')
      await flushPromises()
      expect(api.setPlanRoles).not.toHaveBeenCalled()
      await w.find('.save-plan').trigger('click')
      await flushPromises()
      expect(api.setPlanRoles).toHaveBeenCalledWith('p-student', ['wood-shop'])
      expect(api.setPlanPrices).not.toHaveBeenCalled()
    })

    it('takes a role off a plan', async () => {
      api.listPlans.mockReturnValue(ok([dflt(), plan({ enrolled: 0, extra_roles: ['storage'] })]))
      const w = await mounted()
      await w.find('[data-plan-id="p-student"] .edit-plan').trigger('click')
      const box = w.find('.plan-extra-role[data-role="storage"]')
      expect((box.element as HTMLInputElement).checked).toBe(true)
      await box.setValue(false)
      await w.find('.save-plan').trigger('click')
      await flushPromises()
      expect(api.setPlanRoles).toHaveBeenCalledWith('p-student', [])
    })

    it('lets the default plan name roles, which are not in the configuration', async () => {
      const w = await mounted()
      await w.find('[data-plan-id="p-default"] .edit-plan').trigger('click')
      await w.find('.plan-extra-role[data-role="storage"]').setValue(true)
      expect(w.find('[data-testid="plan-affects"]').text()).toContain('40 enrolled members')
      await w.find('.save-plan').trigger('click')
      await w.find('.save-plan').trigger('click')
      await flushPromises()
      expect(api.updatePlan).toHaveBeenCalledWith('p-default', { offered: true })
      expect(api.setPlanRoles).toHaveBeenCalledWith('p-default', ['storage'])
    })

    it('says so when the plan saved but its roles did not', async () => {
      api.setPlanRoles.mockReturnValue(
        fail('"keyholder" carries staff.access which active does not')
      )
      api.listPlans.mockReturnValue(ok([dflt(), plan({ enrolled: 0 })]))
      const w = await mounted()
      await w.find('[data-plan-id="p-student"] .edit-plan').trigger('click')
      await w.find('.plan-extra-role[data-role="storage"]').setValue(true)
      await w.find('.save-plan').trigger('click')
      await flushPromises()
      const alert = w.find('[role="alert"]')
      expect(alert.text()).toContain('was saved, but its extra roles were not')
      expect(alert.text()).toContain('staff.access')
    })
  })
})
