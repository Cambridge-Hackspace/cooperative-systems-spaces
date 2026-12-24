// Tier 2: MemberMembershipModal (#274).
//
// One member's membership as an admin sees it. Under test: what they owe is
// shown against what their plan charges; moving them names the chosen plan; an
// override cannot be sent without a reason, and is sent as the API expects;
// removing one calls through; history is listed apart from the one in force;
// the person's own role-change rules show how they arrived and what applies,
// and Save sends both, offered only once one changed; their onboarding (#295)
// is shown as the server states it, and left out when it cannot be read.
//
// What this does NOT prove: that an override changes what is charged. The
// unit tests of `dues_for_period` and the e2e stripe stage carry that.

import { beforeEach, describe, expect, it, vi } from 'vitest'
import { config, flushPromises, mount } from '@vue/test-utils'

// The signatures list links each to its signed copy; no router is mounted here.
config.global.stubs = {
  ...config.global.stubs,
  RouterLink: { props: ['to'], template: '<a :href="to"><slot /></a>' },
}

const api = vi.hoisted(() => ({
  listPlans: vi.fn(),
  memberDues: vi.fn(),
  setMemberPlan: vi.fn(),
  setMemberOverride: vi.fn(),
  clearMemberOverride: vi.fn(),
  personAutomation: vi.fn(),
  setPersonAutomation: vi.fn(),
}))
const training = vi.hoisted(() => ({ getSpaceCourseOverview: vi.fn() }))
const signing = vi.hoisted(() => ({ ofMember: vi.fn() }))
vi.mock('@/utils/api', () => ({
  membershipAdminApi: api,
  trainingApi: training,
  memberDocumentsApi: signing,
}))

import MemberMembershipModal from '@/components/MemberMembershipModal.vue'

const ok = <T>(data: T) => Promise.resolve({ success: true, data })
const fail = (error: string) => Promise.resolve({ success: false, error })

const plans = [
  { id: 'p-default', name: 'Full membership', due_amount: '75.00', archived: false },
  { id: 'p-student', name: 'Student', due_amount: '6.00', archived: false },
  { id: 'p-old', name: 'Retired plan', due_amount: '1.00', archived: true },
]
const override = (over: Record<string, unknown> = {}) => ({
  id: 'o-2',
  kind: 'amount',
  amount: '10.00',
  reason: 'hardship rate',
  set_by: 'admin-1',
  ends_at: null,
  revoked_at: null,
  revoked_by: null,
  created_at: '2026-12-01T00:00:00Z',
  ...over,
})
function dues(over: Record<string, unknown> = {}) {
  return {
    plan_id: 'p-default',
    plan_name: 'Full membership',
    enrolled: true,
    next_due_at: '2027-01-15T12:00:00Z',
    balance: '4.00',
    in_force: null,
    plan_due_amount: '75.00',
    due_amount: '75.00',
    exempt: false,
    history: [],
    ...over,
  }
}

beforeEach(() => {
  vi.clearAllMocks()
  api.listPlans.mockReturnValue(ok(plans))
  api.memberDues.mockReturnValue(ok(dues()))
  api.setMemberPlan.mockReturnValue(ok(plans[1]))
  api.setMemberOverride.mockReturnValue(
    ok(dues({ in_force: override(), due_amount: '10.00', history: [override()] }))
  )
  api.clearMemberOverride.mockReturnValue(ok(dues()))
  api.personAutomation.mockReturnValue(ok(rules()))
  training.getSpaceCourseOverview.mockReturnValue(ok(course('incomplete', ['completed', null])))
  signing.ofMember.mockReturnValue(ok([]))
  api.setPersonAutomation.mockImplementation(({ grant, removal }: Record<string, string>) =>
    ok(rules({ grant, removal, effective: { grant: 'automatic', removal: 'automatic' } }))
  )
})

function course(state: string, statuses: (string | null)[]) {
  return {
    state,
    steps: statuses.map((status, i) => ({
      step: { id: `s-${i}`, step_name: `Step ${i + 1}` },
      user_progress: status ? { status } : null,
    })),
  }
}

function rules(over: Record<string, unknown> = {}) {
  return {
    arrival: 'import',
    grant: 'inherit',
    removal: 'inherit',
    effective: { grant: 'automatic', removal: 'shadow' },
    ...over,
  }
}

async function mounted() {
  const w = mount(MemberMembershipModal, { props: { userId: 'u-1', username: 'ada' } })
  await flushPromises()
  return w
}

describe('MemberMembershipModal', () => {
  it('shows what the member owes, and when', async () => {
    const w = await mounted()
    expect(api.memberDues).toHaveBeenCalledWith('u-1')
    expect(w.find('.member-standing').text()).toBe('Enrolled')
    expect(w.find('.member-owes').text()).toBe('75.00')
    expect(w.find('.member-balance').text()).toBe('4.00')
    expect(w.find('.member-next-due').text()).not.toBe('—')
    expect(w.find('.member-no-override').exists()).toBe(true)
  })

  it('shows an override against the plan it departs from', async () => {
    api.memberDues.mockReturnValue(
      ok(dues({ in_force: override(), due_amount: '10.00', history: [override()] }))
    )
    const w = await mounted()
    expect(w.find('.member-owes').text()).toContain('10.00')
    expect(w.find('.member-owes').text()).toContain('plan: 75.00')
    expect(w.find('[data-testid="override-in-force"]').text()).toContain('hardship rate')
  })

  it('says an exempt member owes nothing', async () => {
    const exempt = override({ kind: 'exempt', amount: null, reason: 'founder' })
    api.memberDues.mockReturnValue(
      ok(dues({ in_force: exempt, due_amount: '0.00', exempt: true, history: [exempt] }))
    )
    const w = await mounted()
    expect(w.find('.member-owes').text()).toBe('Nothing (exempt)')
    expect(w.find('[data-testid="override-in-force"]').text()).toContain('Exempt from dues')
  })

  it('offers live plans and the one they are on, and moves them', async () => {
    const w = await mounted()
    const options = w.findAll('.member-plan option').map((o) => o.attributes('value'))
    // The archived plan is not offered to a member who is not on it.
    expect(options).toEqual(['p-default', 'p-student'])
    // Nothing chosen yet: there is nothing to move.
    expect(w.find('.save-member-plan').attributes('disabled')).toBeDefined()

    await w.find('.member-plan').setValue('p-student')
    await w.find('.save-member-plan').trigger('click')
    await flushPromises()
    expect(api.setMemberPlan).toHaveBeenCalledWith('u-1', 'p-student')
    expect(w.emitted('changed')).toHaveLength(1)
  })

  it('keeps showing an archived plan to the member who is on it', async () => {
    api.memberDues.mockReturnValue(ok(dues({ plan_id: 'p-old', plan_name: 'Retired plan' })))
    const w = await mounted()
    const options = w.findAll('.member-plan option').map((o) => o.attributes('value'))
    expect(options).toContain('p-old')
  })

  it('will not send an override without a reason', async () => {
    const w = await mounted()
    await w.find('.override-amount').setValue('10.00')
    expect(w.find('.save-override').attributes('disabled')).toBeDefined()
    await w.find('.override-reason').setValue('   ')
    expect(w.find('.save-override').attributes('disabled')).toBeDefined()
    await w.find('.save-override').trigger('click')
    await flushPromises()
    expect(api.setMemberOverride).not.toHaveBeenCalled()
  })

  it('sets a reduced amount with its reason', async () => {
    const w = await mounted()
    await w.find('.override-amount').setValue(' 10.00 ')
    await w.find('.override-reason').setValue(' hardship rate ')
    await w.find('.save-override').trigger('click')
    await flushPromises()
    expect(api.setMemberOverride).toHaveBeenCalledWith('u-1', {
      kind: 'amount',
      amount: '10.00',
      reason: 'hardship rate',
    })
    // The view is the server's answer, not a guess.
    expect(w.find('.member-owes').text()).toContain('10.00')
    expect(w.emitted('changed')).toHaveLength(1)
  })

  it('sets an exemption with no amount, and an end when one is given', async () => {
    const w = await mounted()
    await w.find('.override-kind').setValue('exempt')
    expect(w.find('.override-amount').exists()).toBe(false)
    await w.find('.override-reason').setValue('founder')
    await w.find('.override-ends').setValue('2027-06-30')
    await w.find('.save-override').trigger('click')
    await flushPromises()
    const [uid, body] = api.setMemberOverride.mock.calls[0] as [
      string,
      { kind: string; reason: string; ends_at: string },
    ]
    expect(uid).toBe('u-1')
    expect(body.kind).toBe('exempt')
    expect(body.reason).toBe('founder')
    expect('amount' in body).toBe(false)
    // The end of the chosen day, as an instant.
    expect(new Date(body.ends_at).getTime()).toBe(new Date('2027-06-30T23:59:59').getTime())
  })

  it('removes an override', async () => {
    api.memberDues.mockReturnValue(
      ok(dues({ in_force: override(), due_amount: '10.00', history: [override()] }))
    )
    const w = await mounted()
    await w.find('.clear-override').trigger('click')
    await flushPromises()
    expect(api.clearMemberOverride).toHaveBeenCalledWith('u-1')
    expect(w.find('.member-no-override').exists()).toBe(true)
  })

  it('lists earlier overrides apart from the one in force', async () => {
    const old = override({
      id: 'o-1',
      amount: '3.00',
      reason: 'first rate',
      revoked_at: '2026-12-01T00:00:00Z',
    })
    api.memberDues.mockReturnValue(
      ok(dues({ in_force: override(), due_amount: '10.00', history: [override(), old] }))
    )
    const w = await mounted()
    const history = w.find('[data-testid="override-history"]')
    expect(history.findAll('li')).toHaveLength(1)
    expect(history.text()).toContain('first rate')
    expect(history.text()).not.toContain('hardship rate')
  })

  it('shows what the server refused and keeps the form', async () => {
    api.setMemberOverride.mockReturnValue(fail('amount must be greater than zero'))
    const w = await mounted()
    await w.find('.override-amount').setValue('0')
    await w.find('.override-reason').setValue('free')
    await w.find('.save-override').trigger('click')
    await flushPromises()
    expect(w.find('[role="alert"]').text()).toContain('greater than zero')
    expect((w.find('.override-reason').element as HTMLInputElement).value).toBe('free')
  })

  it('shows how they arrived and what applies, and saves their own rules', async () => {
    const w = mount(MemberMembershipModal, { props: { userId: 'u-1', username: 'ida' } })
    await flushPromises()
    const arrival = w.find('.member-arrival').text()
    expect(arrival).toContain('Brought over from Stripe')
    expect(arrival).toContain('lapsed — propose it')
    expect((w.find('.person-removal').element as HTMLSelectElement).value).toBe('inherit')
    expect(w.find('.save-person-automation').attributes('disabled')).toBeDefined()
    await w.find('.person-removal').setValue('automatic')
    expect(w.find('.save-person-automation').attributes('disabled')).toBeUndefined()
    await w.find('.save-person-automation').trigger('click')
    await flushPromises()
    expect(api.setPersonAutomation).toHaveBeenCalledWith('u-1', {
      grant: 'inherit',
      removal: 'automatic',
    })
    expect(w.find('.member-arrival').text()).toContain('lapsed — make the change')
    expect(w.emitted('changed')).toHaveLength(1)
  })

  it('says so when they have no Stripe link', async () => {
    api.personAutomation.mockReturnValue(ok(rules({ arrival: null })))
    const w = mount(MemberMembershipModal, { props: { userId: 'u-1', username: 'nell' } })
    await flushPromises()
    expect(w.find('.member-arrival').text()).toContain('No Stripe link')
  })

  it('shows their onboarding as the server states it, for this member', async () => {
    const w = await mounted()
    expect(training.getSpaceCourseOverview).toHaveBeenCalledWith('u-1')
    const line = w.find('.member-onboarding')
    expect(line.attributes('data-state')).toBe('incomplete')
    expect(line.text()).toContain('1 of 2')
  })

  it('says complete only when the server says complete', async () => {
    training.getSpaceCourseOverview.mockReturnValue(
      ok(course('complete', ['completed', 'completed']))
    )
    const w = await mounted()
    expect(w.find('.member-onboarding').text()).toContain('Complete: all 2')
  })

  it('says the space has no course, rather than complete, when there is none', async () => {
    training.getSpaceCourseOverview.mockReturnValue(ok(course('no_course', [])))
    const w = await mounted()
    expect(w.find('.member-onboarding').text()).toContain('no onboarding course')
  })

  it('leaves onboarding out when it cannot be read', async () => {
    training.getSpaceCourseOverview.mockReturnValue(fail('Forbidden'))
    const w = await mounted()
    expect(w.find('.member-onboarding').exists()).toBe(false)
    expect(w.find('[role="alert"]').exists()).toBe(false)
  })

  it('lists what they have signed, each linked to its signed copy', async () => {
    signing.ofMember.mockReturnValue(
      ok([
        {
          id: 'sig-1',
          title: 'Liability waiver',
          version: 3,
          method: 'drawn',
          signed_at: '2026-12-20T10:00:00Z',
        },
      ])
    )
    const w = mount(MemberMembershipModal, {
      props: { userId: 'u-1', username: 'ada' },
      global: { stubs: { RouterLink: { props: ['to'], template: '<a :href="to"><slot /></a>' } } },
    })
    await flushPromises()
    expect(signing.ofMember).toHaveBeenCalledWith('u-1')
    const row = w.find('[data-testid="member-signatures"] li')
    expect(row.text()).toContain('Liability waiver')
    expect(row.text()).toContain('version 3')
    expect(row.find('a').attributes('href')).toBe('/signatures/sig-1')
  })

  it('shows no signatures section when there are none', async () => {
    const w = await mounted()
    expect(w.find('[data-testid="member-signatures"]').exists()).toBe(false)
  })
})
