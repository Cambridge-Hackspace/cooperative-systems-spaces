// The home page's onboarding prompt (#298).
//
// A member the onboarding gate holds is told, first thing, that their door
// access waits on the waiver, and where to go. Nobody else sees it, and a
// visitor or a server without membership is not even asked about.
//
// What this does not prove: that the server says `onboarding_waiting` truly.
// That is onboarding.mjs against the stack.

import { describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { createTestingPinia } from '@pinia/testing'

const get = vi.hoisted(() => vi.fn())
vi.mock('@/utils/api', () => ({ apiClient: { get } }))

import OnboardingPrompt from '@/components/OnboardingPrompt.vue'

async function prompt({ signedIn = true, membership = true } = {}) {
  const w = mount(OnboardingPrompt, {
    global: {
      plugins: [
        createTestingPinia({
          createSpy: vi.fn,
          stubActions: false,
          initialState: {
            auth: { user: signedIn ? { id: 'u1', username: 'ada' } : null },
            config: { config: { membership: { enabled: membership } } },
          },
        }),
      ],
      stubs: { RouterLink: { props: ['to'], template: '<a :href="to"><slot /></a>' } },
    },
  })
  await flushPromises()
  return w
}

// Each test sets its own answer and clears the count itself. A beforeEach
// hook here made vitest report the read-fails case's rejection -- which the
// component catches -- as that test's own error; without a hook it does not.

describe('OnboardingPrompt', () => {
  it('tells a waiting member what their access waits on, and where to go', async () => {
    get.mockClear()
    get.mockResolvedValue({ success: true, data: { onboarding_waiting: true } })
    const w = await prompt()
    const p = w.find('[data-test="onboarding-prompt"]')
    expect(p.exists()).toBe(true)
    expect(p.text()).toContain('Sign the membership waiver to activate your access')
    expect(p.find('a').attributes('href')).toBe('/onboarding')
    expect(get).toHaveBeenCalledWith('/membership')
  })

  it('shows nothing to a member who is not waiting', async () => {
    get.mockClear()
    get.mockResolvedValue({ success: true, data: { onboarding_waiting: false } })
    const w = await prompt()
    expect(get).toHaveBeenCalledTimes(1)
    expect(w.find('[data-test="onboarding-prompt"]').exists()).toBe(false)
  })

  it('asks nothing for a visitor, or on a server without membership', async () => {
    get.mockClear()
    await prompt({ signedIn: false })
    await prompt({ membership: false })
    expect(get).not.toHaveBeenCalled()
  })

  it('shows nothing, rather than an error, when the read fails', async () => {
    get.mockClear()
    get.mockImplementation(() => Promise.reject(new Error('offline')))
    const w = await prompt()
    expect(w.find('[data-test="onboarding-prompt"]').exists()).toBe(false)
    expect(w.find('[role="alert"]').exists()).toBe(false)
  })

  // #299: an existing member in the launch's grace is told their deadline.
  it("tells a member in the launch's grace their deadline", async () => {
    get.mockClear()
    get.mockResolvedValue({
      success: true,
      data: { onboarding_waiting: true, onboarding_deadline: '2027-04-25T12:00:00Z' },
    })
    const w = await prompt()
    expect(w.find('[data-test="onboarding-deadline"]').text()).toContain(
      new Date('2027-04-25T12:00:00Z').toLocaleDateString()
    )
  })

  it('shows no deadline to a new member, who has none', async () => {
    get.mockClear()
    get.mockResolvedValue({
      success: true,
      data: { onboarding_waiting: true, onboarding_deadline: null },
    })
    const w = await prompt()
    expect(w.find('[data-test="onboarding-prompt"]').exists()).toBe(true)
    expect(w.find('[data-test="onboarding-deadline"]').exists()).toBe(false)
  })
})
