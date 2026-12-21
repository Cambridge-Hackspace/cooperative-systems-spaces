// Tier 2: MembershipCard (#275).
//
// The member's own membership on their profile. Under test: the plan and what
// they owe are shown (an override's amount, or an exemption, not the plan's
// list price); a choice of plan is put only to someone who has one to make;
// the chosen plan is what the checkout names; and a plan that is not offered
// reaches the screen only as the member's own.
//
// What this does NOT prove: that the server withholds plans that are not
// offered -- the card shows what it is given. The unit test of
// `member_may_see` and the e2e stripe stage carry that. Nor that paying puts
// the member on the plan: the e2e prices section does.

import { beforeEach, describe, expect, it, vi } from 'vitest'
import { createTestingPinia } from '@pinia/testing'
import { flushPromises, mount } from '@vue/test-utils'

const api = vi.hoisted(() => ({ get: vi.fn(), post: vi.fn() }))
vi.mock('@/utils/api', () => ({ apiClient: api }))

import MembershipCard from '@/components/MembershipCard.vue'
import { useConfigStore } from '@/stores/config'

const ok = <T>(data: T) => Promise.resolve({ success: true, data })

function membership(over: Record<string, unknown> = {}) {
  return {
    enrolled: false,
    is_member: false,
    balance: '0.00',
    currency: 'USD',
    next_due_at: null,
    has_subscription: false,
    plan_name: 'Full membership',
    plan_id: 'p-full',
    due_period: 'monthly',
    due_amount: '75.00',
    dues_exempt: false,
    ...over,
  }
}
const full = {
  id: 'p-full',
  name: 'Full membership',
  description: '',
  due_amount: '75.00',
  due_period: 'monthly',
  mine: true,
  can_subscribe: true,
}
const student = {
  id: 'p-student',
  name: 'Student',
  description: 'With a current student card',
  due_amount: '20.00',
  due_period: 'quarterly',
  mine: false,
  can_subscribe: true,
}

/** Answer the two reads the card makes; `plans` may be a rejection. */
function serve(view: unknown, plans: unknown[] | Error) {
  api.get.mockImplementation((url: string) => {
    if (url === '/membership') return ok(view)
    if (url === '/membership/plans') {
      return plans instanceof Error ? Promise.reject(plans) : ok(plans)
    }
    return Promise.reject(new Error(`unexpected GET ${url}`))
  })
}

async function mounted(stripe = true) {
  const pinia = createTestingPinia({ createSpy: vi.fn, stubActions: true })
  vi.mocked(useConfigStore(pinia).stripeEnabled).mockReturnValue(stripe)
  const w = mount(MembershipCard, { global: { plugins: [pinia] } })
  await flushPromises()
  return w
}

beforeEach(() => {
  vi.clearAllMocks()
  api.post.mockReturnValue(ok({ url: 'https://stripe.test/checkout/cs_1' }))
  // The card navigates by assigning location.href; give it somewhere to land.
  Object.defineProperty(window, 'location', { value: { href: '' }, writable: true })
})

describe('what the member is shown', () => {
  it('names their plan and what it costs them', async () => {
    serve(membership({ enrolled: true, is_member: true, next_due_at: '2027-01-15T12:00:00Z' }), [
      full,
    ])
    const w = await mounted()
    expect(w.find('.card-title').text()).toBe('Full membership')
    expect(w.find('.membership-dues').text()).toBe('USD 75.00 a month')
    expect(w.text()).toContain('Next dues due:')
  })

  it('shows their own amount when it differs from the plan', async () => {
    // The plan lists 75.00; this member owes 10.00. The card says 10.00.
    serve(membership({ due_amount: '10.00' }), [full])
    const w = await mounted()
    expect(w.find('.membership-dues').text()).toBe('USD 10.00 a month')
  })

  it('says an exempt member is exempt, not that they owe 0.00', async () => {
    serve(membership({ due_amount: '0.00', dues_exempt: true }), [full])
    const w = await mounted()
    expect(w.find('.membership-dues').text()).toBe('Exempt from dues')
  })

  it('spells the period of the plan they are on', async () => {
    serve(membership({ plan_name: 'Student', due_amount: '20.00', due_period: 'quarterly' }), [])
    const w = await mounted()
    expect(w.find('.membership-dues').text()).toBe('USD 20.00 a quarter')
  })
})

describe('choosing a plan', () => {
  it('is skipped with one plan on offer, and checkout names no plan', async () => {
    serve(membership(), [full])
    const w = await mounted()
    expect(w.find('[data-testid="plan-chooser"]').exists()).toBe(false)
    await w.find('.membership-start').trigger('click')
    await flushPromises()
    expect(api.post).toHaveBeenCalledWith('/stripe/checkout', { mode: 'subscription' })
  })

  it('is put to a member with two plans to pick from, their own first chosen', async () => {
    serve(membership(), [full, student])
    const w = await mounted()
    const chooser = w.find('[data-testid="plan-chooser"]')
    expect(chooser.findAll('input[type="radio"]')).toHaveLength(2)
    expect(chooser.find('[data-plan-choice="p-student"]').text()).toContain('USD 20.00 a quarter')
    expect(chooser.find('[data-plan-choice="p-student"]').text()).toContain('current student card')
    expect(chooser.find('[data-plan-choice="p-full"]').text()).toContain('your plan')
    expect(chooser.find('[data-plan-choice="p-student"]').text()).not.toContain('your plan')
    const checked = chooser.find('input:checked').element as HTMLInputElement
    expect(checked.value).toBe('p-full')
  })

  it('sends the chosen plan to checkout, and goes where Stripe says', async () => {
    serve(membership(), [full, student])
    const w = await mounted()
    await w.find('[data-plan-choice="p-student"] input').setValue(true)
    await w.find('.membership-start').trigger('click')
    await flushPromises()
    expect(api.post).toHaveBeenCalledWith('/stripe/checkout', {
      mode: 'subscription',
      plan_id: 'p-student',
    })
    expect(window.location.href).toBe('https://stripe.test/checkout/cs_1')
  })

  it('names no plan on a one-time payment: that buys periods of their own plan', async () => {
    serve(membership(), [full, student])
    const w = await mounted()
    await w.find('[data-plan-choice="p-student"] input').setValue(true)
    await w.find('.membership-oneshot').trigger('click')
    await flushPromises()
    expect(api.post).toHaveBeenCalledWith('/stripe/checkout', { mode: 'one_shot' })
  })

  it('offers only plans that can be subscribed to', async () => {
    // Their own plan has no Stripe price (an admin put them on it); two others do.
    const own = { ...full, id: 'p-own', name: 'Grandfathered', can_subscribe: false }
    serve(membership({ plan_name: 'Grandfathered', plan_id: 'p-own' }), [
      own,
      { ...full, mine: false },
      student,
    ])
    const w = await mounted()
    const chooser = w.find('[data-testid="plan-chooser"]')
    expect(chooser.find('[data-plan-choice="p-own"]').exists()).toBe(false)
    expect(chooser.findAll('input[type="radio"]')).toHaveLength(2)
    // Still shown as theirs, in the title.
    expect(w.find('.card-title').text()).toBe('Grandfathered')
  })

  it('sends a subscriber to the billing portal instead of a second checkout', async () => {
    serve(membership({ enrolled: true, has_subscription: true }), [full, student])
    const w = await mounted()
    expect(w.find('[data-testid="plan-chooser"]').exists()).toBe(false)
    expect(w.find('.membership-change-plan-note').text()).toContain('Manage / cancel')
    expect(w.find('.membership-manage').exists()).toBe(true)
  })

  it('says nothing about changing plan when there is nothing to change to', async () => {
    serve(membership({ enrolled: true, has_subscription: true }), [full])
    const w = await mounted()
    expect(w.find('.membership-change-plan-note').exists()).toBe(false)
  })

  it('still works as one membership when the plans cannot be read', async () => {
    serve(membership(), new Error('Network Error'))
    const w = await mounted()
    expect(w.find('[role="alert"]').exists()).toBe(false)
    expect(w.find('[data-testid="plan-chooser"]').exists()).toBe(false)
    await w.find('.membership-start').trigger('click')
    await flushPromises()
    expect(api.post).toHaveBeenCalledWith('/stripe/checkout', { mode: 'subscription' })
  })

  it('offers no choice where online payment is off', async () => {
    serve(membership(), [full, student])
    const w = await mounted(false)
    expect(w.find('[data-testid="plan-chooser"]').exists()).toBe(false)
    expect(w.find('.membership-start').exists()).toBe(false)
  })
})
