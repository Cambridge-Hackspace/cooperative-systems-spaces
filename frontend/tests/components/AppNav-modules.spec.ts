// The site's navigation draws the enabled modules' entries (#306).
//
// App.vue writes its navigation three times: the desktop bar, the mobile menu
// and the footer. A module's entry -- the calendar's Events -- must appear in
// all three when its module is on and in none when it is off; that is the
// promise one list makes and three hand-written links could not keep.
//
// What this does not prove: that the page behind the entry opens. That is
// router-modules.spec (and the browser tier's modules.spec).

import { beforeEach, describe, expect, it, vi } from 'vitest'
import { createTestingPinia } from '@pinia/testing'
import { flushPromises, mount } from '@vue/test-utils'

const api = vi.hoisted(() => ({ get: vi.fn(), post: vi.fn() }))
vi.mock('@/utils/api', () => ({ apiClient: api, userApi: {}, adminApi: {}, profileApi: {} }))

const route = vi.hoisted(() => ({ name: 'home', path: '/', params: {}, meta: {} }))
vi.mock('vue-router', async () => {
  const actual = await vi.importActual<Record<string, unknown>>('vue-router')
  return {
    ...actual,
    useRoute: () => route,
    useRouter: () => ({
      push: vi.fn(),
      replace: vi.fn(),
      currentRoute: { value: {} },
      afterEach: () => {},
    }),
  }
})

import App from '@/App.vue'

/** Each place the navigation is drawn, by the element that holds it. */
const PLACES = {
  mobile: '.dropdown-content',
  desktop: '.menu-horizontal',
  footer: 'footer nav',
} as const

async function app(calendar: boolean, routeName = 'home') {
  route.name = routeName
  api.get.mockImplementation((path: string) =>
    Promise.resolve(
      path === '/config/public'
        ? { success: true, data: { calendar: { enabled: calendar } } }
        : { success: false }
    )
  )
  const w = mount(App, {
    global: {
      plugins: [createTestingPinia({ createSpy: vi.fn, stubActions: false })],
      stubs: {
        RouterLink: { props: ['to'], template: '<a :href="String(to)"><slot /></a>' },
        RouterView: { template: '<div />' },
      },
      mocks: { $route: route },
    },
  })
  await flushPromises()
  return w
}

beforeEach(() => {
  api.get.mockReset()
  localStorage.clear()
  vi.spyOn(console, 'log').mockImplementation(() => {})
  vi.spyOn(console, 'error').mockImplementation(() => {})
})

describe('the navigation', () => {
  it.each(Object.entries(PLACES))(
    'has Events in the %s navigation when the calendar is on',
    async (_, at) => {
      const w = await app(true)
      const links = w.find(at).findAll('a[href="/events"]')
      expect(links).toHaveLength(1)
      expect(links[0].text()).toBe('Events')
    }
  )

  it.each(Object.entries(PLACES))(
    'has no Events in the %s navigation when the calendar is off',
    async (_, at) => {
      const w = await app(false)
      // That navigation drew -- its About link is there -- so the absence is
      // the module's.
      expect(w.find(at).find('a[href="/about"]').exists()).toBe(true)
      expect(w.find(at).find('a[href="/events"]').exists()).toBe(false)
    }
  )

  it("marks Events as the page you are on, in the desktop bar, on the calendar's page", async () => {
    const on = await app(true, 'events')
    expect(on.find(`${PLACES.desktop} a[href="/events"]`).classes()).toContain('active')
    const off = await app(true, 'about')
    expect(off.find(`${PLACES.desktop} a[href="/events"]`).classes()).not.toContain('active')
  })
})
