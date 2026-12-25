// Where #298's pieces sit: the home page leads with the onboarding prompt,
// and the membership admin page carries the waiting list. Each piece's own
// behaviour is its own spec (OnboardingPrompt, OnboardingWaitingCard); this
// holds only that the pages include them, which nothing else would notice.

import { describe, expect, it, vi } from 'vitest'
import { flushPromises, shallowMount } from '@vue/test-utils'
import { createTestingPinia } from '@pinia/testing'

vi.mock('@/utils/api', () => ({
  apiClient: { get: vi.fn().mockResolvedValue({ success: false }), post: vi.fn() },
  schedulesApi: { publicList: vi.fn().mockResolvedValue({ success: false }) },
  homeLinksApi: { publicList: vi.fn().mockResolvedValue({ success: false }) },
}))

import HomeView from '@/views/HomeView.vue'
import MembershipManagement from '@/components/MembershipManagement.vue'
import OnboardingPrompt from '@/components/OnboardingPrompt.vue'
import OnboardingWaitingCard from '@/components/OnboardingWaitingCard.vue'

const global = () => ({
  plugins: [createTestingPinia({ createSpy: vi.fn, stubActions: false })],
  stubs: { RouterLink: true },
})

describe("onboarding's place on the pages", () => {
  it('leads the home page with the prompt', async () => {
    const w = shallowMount(HomeView, { global: global() })
    await flushPromises()
    const prompt = w.findComponent(OnboardingPrompt)
    expect(prompt.exists()).toBe(true)
    // First thing on the page, ahead of the welcome or the invitation to join.
    expect((w.element as HTMLElement).firstElementChild).toBe(prompt.element)
  })

  it('puts the waiting list on the membership admin page', async () => {
    const w = shallowMount(MembershipManagement, { global: global() })
    await flushPromises()
    expect(w.findComponent(OnboardingWaitingCard).exists()).toBe(true)
  })
})
