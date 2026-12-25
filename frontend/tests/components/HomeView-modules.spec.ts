// The home page draws the enabled modules' sections (#306).
//
// The calendar's coming events used to sit on the home page whatever the
// server said; with the calendar off, the server answers every events request
// with an empty list, so the section was an empty box. It is now the calendar
// module's home slot: there when the calendar is on, gone when it is off, and
// still given the site's timezone rather than the reader's.
//
// The events list itself is stood in for; what it shows is CalendarEvents.spec.

import { describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { createTestingPinia } from '@pinia/testing'

vi.mock('@/utils/api', () => ({
  apiClient: { get: vi.fn().mockResolvedValue({ success: false }) },
  schedulesApi: { publicList: vi.fn().mockResolvedValue({ success: false }) },
  homeLinksApi: { publicList: vi.fn().mockResolvedValue({ success: false }) },
}))

vi.mock('@/components/CalendarEvents.vue', async () => {
  const { h } = await import('vue')
  return {
    default: {
      name: 'CalendarEvents',
      props: ['timezone'],
      setup: (props: { timezone: string }) => () =>
        h('div', { 'data-test': 'calendar-events' }, props.timezone),
    },
  }
})

import HomeView from '@/views/HomeView.vue'

async function home(calendar: boolean) {
  const w = mount(HomeView, {
    global: {
      plugins: [
        createTestingPinia({
          createSpy: vi.fn,
          stubActions: false,
          initialState: {
            config: {
              config: { calendar: { enabled: calendar, timezone: 'Europe/London' } },
            },
          },
        }),
      ],
      stubs: {
        RouterLink: { props: ['to'], template: '<a :href="String(to)"><slot /></a>' },
        BrandPage: { template: '<div data-test="brand-page"></div>' },
      },
    },
  })
  await flushPromises()
  await vi.dynamicImportSettled()
  await flushPromises()
  return w
}

describe('the home page', () => {
  it("has the coming events, in the site's timezone, when the calendar is on", async () => {
    const w = await home(true)
    const events = w.find('[data-test="home-events"] [data-test="calendar-events"]')
    expect(events.exists()).toBe(true)
    expect(events.text()).toBe('Europe/London')
  })

  it('has no events section when the calendar is off', async () => {
    const w = await home(false)
    // The page drew -- the space's own front page is there -- so the absence
    // is the module's.
    expect(w.find('[data-test="brand-page"]').exists()).toBe(true)
    expect(w.find('[data-test="home-events"]').exists()).toBe(false)
    expect(w.find('[data-test="calendar-events"]').exists()).toBe(false)
  })
})
