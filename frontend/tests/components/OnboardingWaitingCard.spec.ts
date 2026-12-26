// The admin's onboarding card (#298): who waits, and the emails as they would
// be sent, read before onboarding mail is switched on.

import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'

const api = vi.hoisted(() => ({
  onboarding: vi.fn(),
  onboardingPreview: vi.fn(),
  launchOnboarding: vi.fn(),
}))
vi.mock('@/utils/api', () => ({ membershipAdminApi: api }))

import OnboardingWaitingCard from '@/components/OnboardingWaitingCard.vue'

const status = (over: Record<string, unknown> = {}) => ({
  required: true,
  emails: false,
  reminder_days: 7,
  reminder_max: 4,
  waiting: [
    {
      user_id: 'u1',
      full_name: 'Ona Boarding',
      email: 'ona@example.invalid',
      held_since: '2027-01-01T12:00:00Z',
      last_reminded_at: null,
      emails_sent: 0,
      days_waiting: 9,
      deadline: null,
    },
  ],
  ...over,
})

async function card() {
  const w = mount(OnboardingWaitingCard)
  await flushPromises()
  return w
}

beforeEach(() => {
  api.onboarding.mockReset()
  api.onboardingPreview.mockReset()
  api.launchOnboarding.mockReset()
})

describe('OnboardingWaitingCard', () => {
  it('lists who waits, with how long and what they were sent', async () => {
    api.onboarding.mockResolvedValue({ success: true, data: status() })
    const w = await card()
    const rows = w.findAll('[data-test="onboarding-row"]')
    expect(rows).toHaveLength(1)
    const cells = rows[0].findAll('td').map((c) => c.text())
    expect(cells[0]).toContain('Ona Boarding')
    expect(cells[2]).toBe('9')
    expect(cells[3]).toBe('0')
    expect(cells[4]).toBe('—')
    // No launch deadline for a new member.
    expect(cells[5]).toBe('—')
    expect(w.text()).toContain('Gate on')
    expect(w.text()).toContain('Emails off')
    expect(w.text()).toContain('every 7 days, at most 4')
  })

  it('says when nobody waits', async () => {
    api.onboarding.mockResolvedValue({ success: true, data: status({ waiting: [] }) })
    const w = await card()
    expect(w.find('[data-test="onboarding-nobody"]').exists()).toBe(true)
  })

  it('shows the emails exactly as the server would send them, and hides them again', async () => {
    api.onboarding.mockResolvedValue({ success: true, data: status() })
    api.onboardingPreview.mockResolvedValue({
      success: true,
      data: [
        { kind: 'first', subject: 'Sign the waiver', body: 'Line one\nLine two' },
        { kind: 'reminder', number: 1, of: 4, subject: 'Reminder', body: 'Reminder body' },
      ],
    })
    const w = await card()
    await w.find('[data-test="onboarding-preview"]').trigger('click')
    await flushPromises()
    const first = w.find('[data-test="onboarding-mail-first"]')
    expect(first.text()).toContain('Sign the waiver')
    expect(first.find('pre').text()).toBe('Line one\nLine two')
    expect(w.find('[data-test="onboarding-mail-reminder"]').text()).toContain('up to 4')
    await w.find('[data-test="onboarding-preview"]').trigger('click')
    expect(w.find('[data-test="onboarding-mail-first"]').exists()).toBe(false)
  })

  it('shows a failed load', async () => {
    api.onboarding.mockResolvedValue({ success: false, error: 'membership is off' })
    const w = await card()
    expect(w.find('[role="alert"]').text()).toContain('membership is off')
  })

  // #299: the launch is counted first, then run by a second, deliberate press.
  const plan = (over: Record<string, unknown> = {}) => ({
    dry_run: true,
    members: 40,
    already_finished: 3,
    already_in_grace: 0,
    to_be_given_grace: 37,
    given_grace: 0,
    deadline: '2027-04-25T12:00:00Z',
    gate_on: false,
    emails_on: false,
    ...over,
  })

  it('counts who the launch would move before it moves anyone', async () => {
    api.onboarding.mockResolvedValue({ success: true, data: status() })
    api.launchOnboarding.mockResolvedValue({ success: true, data: plan() })
    const w = await card()
    await w.find('[data-test="onboarding-dry-run"]').trigger('click')
    await flushPromises()
    expect(api.launchOnboarding).toHaveBeenCalledTimes(1)
    expect(api.launchOnboarding).toHaveBeenCalledWith(true)
    expect(w.find('[data-test="onboarding-plan-moves"]').text()).toContain('37 would be given')
    expect(w.find('[data-test="onboarding-plan"]').text()).toContain('nobody is emailed')
  })

  it('launches on the second press, and lists the result', async () => {
    api.onboarding.mockResolvedValue({ success: true, data: status() })
    api.launchOnboarding
      .mockResolvedValueOnce({ success: true, data: plan() })
      .mockResolvedValueOnce({
        success: true,
        data: plan({ dry_run: false, given_grace: 37 }),
      })
    const w = await card()
    await w.find('[data-test="onboarding-dry-run"]').trigger('click')
    await flushPromises()
    await w.find('[data-test="onboarding-launch-confirm"]').trigger('click')
    await flushPromises()
    expect(api.launchOnboarding).toHaveBeenLastCalledWith(false)
    expect(w.find('[data-test="onboarding-launched"]').text()).toContain('37 members have until')
    // The list is read again, to show who now has a deadline.
    expect(api.onboarding).toHaveBeenCalledTimes(2)
  })

  it('offers no launch when it would move nobody', async () => {
    api.onboarding.mockResolvedValue({ success: true, data: status() })
    api.launchOnboarding.mockResolvedValue({ success: true, data: plan({ to_be_given_grace: 0 }) })
    const w = await card()
    await w.find('[data-test="onboarding-dry-run"]').trigger('click')
    await flushPromises()
    expect(w.find('[data-test="onboarding-launch-confirm"]').attributes('disabled')).toBeDefined()
  })

  it("shows a member's launch deadline in the list", async () => {
    api.onboarding.mockResolvedValue({
      success: true,
      data: status({
        waiting: [{ ...status().waiting[0], deadline: '2027-04-25T12:00:00Z' }],
      }),
    })
    const w = await card()
    const cells = w.findAll('[data-test="onboarding-row"] td').map((c) => c.text())
    expect(cells[5]).toBe(new Date('2027-04-25T12:00:00Z').toLocaleDateString())
  })

  it('shows a refused launch', async () => {
    api.onboarding.mockResolvedValue({ success: true, data: status() })
    api.launchOnboarding.mockResolvedValue({ success: false, error: 'no onboarding course yet' })
    const w = await card()
    await w.find('[data-test="onboarding-dry-run"]').trigger('click')
    await flushPromises()
    expect(w.find('[role="alert"]').text()).toContain('no onboarding course yet')
  })
})
