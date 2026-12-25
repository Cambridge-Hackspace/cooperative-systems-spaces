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
vi.mock('@/utils/api', () => ({
  apiClient: api,
  userApi: {},
  adminApi: {},
  profileApi: {},
  // Signed in, the shell loads the tiers; none come back, which it tolerates.
  rolesApi: { tiers: () => Promise.resolve({ success: false }) },
}))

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

/** Who /auth/me says is signed in: nobody, unless a case says otherwise. */
let me: { permissions: string[] } | null = null

async function app(
  calendar: boolean,
  routeName = 'home',
  pages: Record<string, unknown> = {},
  more: Record<string, unknown> = {}
) {
  route.name = routeName
  api.get.mockImplementation((path: string) =>
    Promise.resolve(
      path === '/config/public'
        ? { success: true, data: { calendar: { enabled: calendar }, pages, ...more } }
        : path === '/auth/me' && me
          ? {
              success: true,
              data: {
                id: 'u1',
                username: 'ada',
                role: 'x',
                roles: [],
                permissions: me.permissions,
              },
            }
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
  me = null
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

describe('the wiki and site entries', () => {
  const both = { wiki_enabled: true, wiki_link: 'Both', site_enabled: true, site_link: 'Both' }

  it.each([
    ['mobile', PLACES.mobile],
    ['desktop', PLACES.desktop],
  ])('are in the %s navigation when their modules are on', async (_, at) => {
    const w = await app(false, 'home', both)
    expect(w.find(at).find('a[href="/wiki"]').text()).toBe('Wiki')
    expect(w.find(at).find('a[href="/page"]').text()).toBe('Pages')
  })

  it('stay out of the footer, which never had them', async () => {
    const w = await app(true, 'home', both)
    expect(w.find(`${PLACES.footer} a[href="/events"]`).exists()).toBe(true)
    expect(w.find(`${PLACES.footer} a[href="/wiki"]`).exists()).toBe(false)
    expect(w.find(`${PLACES.footer} a[href="/page"]`).exists()).toBe(false)
  })

  it('are left out when the link setting keeps them off the navigation', async () => {
    const w = await app(false, 'home', { ...both, wiki_link: 'HomePage', site_link: 'None' })
    expect(w.find(`${PLACES.desktop} a[href="/about"]`).exists()).toBe(true)
    expect(w.find('a[href="/wiki"]').exists()).toBe(false)
    expect(w.find('a[href="/page"]').exists()).toBe(false)
  })

  it('mark the wiki as the page you are on, on any wiki page', async () => {
    const w = await app(false, 'wiki', both)
    expect(w.find(`${PLACES.desktop} a[href="/wiki"]`).classes()).toContain('active')
    expect(w.find(`${PLACES.desktop} a[href="/page"]`).classes()).not.toContain('active')
  })
})

describe("cmi5's entries", () => {
  const cmi5On = { cmi5: { enabled: true } }
  const ADMIN = ['member.access', 'staff.access', 'admin.access']

  it.each([
    ['mobile', PLACES.mobile],
    ['desktop', PLACES.desktop],
  ])('give My Modules to a signed-in member in the %s navigation', async (_, at) => {
    me = { permissions: [] }
    const w = await app(false, 'home', {}, cmi5On)
    expect(w.find(at).find('a[href="/modules"]').text()).toBe('My Modules')
  })

  it('give a visitor no My Modules', async () => {
    const w = await app(false, 'home', {}, cmi5On)
    expect(w.find(`${PLACES.desktop} a[href="/about"]`).exists()).toBe(true)
    expect(w.find('a[href="/modules"]').exists()).toBe(false)
  })

  it('put Training Modules in both Admin menus for an admin, after the core entries', async () => {
    me = { permissions: ADMIN }
    const w = await app(false, 'home', {}, cmi5On)
    for (const at of [PLACES.mobile, PLACES.desktop]) {
      const admin = w.find(at).find('details ul')
      const labels = admin.findAll('a').map((a) => a.text())
      expect(labels).toEqual(['Dashboard', 'Roster', 'Audit Log', 'Training Modules'])
      expect(admin.find('a[href="/admin/cmi5"]').exists()).toBe(true)
    }
    // And only there: not in the main list, not in the footer.
    expect(w.find(`${PLACES.footer} a[href="/admin/cmi5"]`).exists()).toBe(false)
    expect(w.findAll('a[href="/admin/cmi5"]')).toHaveLength(2)
  })

  it('are gone, for an admin too, when cmi5 is off', async () => {
    me = { permissions: ADMIN }
    const w = await app(false, 'home', {}, { cmi5: { enabled: false } })
    expect(w.find(`${PLACES.desktop} details ul a[href="/admin/roster"]`).exists()).toBe(true)
    expect(w.find('a[href="/modules"]').exists()).toBe(false)
    expect(w.find('a[href="/admin/cmi5"]').exists()).toBe(false)
  })
})
