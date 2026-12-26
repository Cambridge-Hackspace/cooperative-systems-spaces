// The admin's onboarding card (#298): who waits, and the emails as they would
// be sent, read before onboarding mail is switched on.

import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'

const api = vi.hoisted(() => ({ onboarding: vi.fn(), onboardingPreview: vi.fn() }))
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
})
