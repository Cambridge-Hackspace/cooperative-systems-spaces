// Features are modules the app is assembled from (#306).
//
// Two layers here: the registry's own functions and the config store's shared
// first load. The real router, which must not know a disabled module's pages,
// is tests/components/router-modules.spec.ts: it imports every view, so it
// stays out of the strict project this directory belongs to.
//
// What this does not prove: that the server refuses a disabled module's API.
// That is the server's own gate.

import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createPinia, setActivePinia } from 'pinia'
import { createMemoryHistory, createRouter } from 'vue-router'
import type { PublicConfig } from '@/stores/config'

const api = vi.hoisted(() => ({ get: vi.fn() }))
vi.mock('@/utils/api', () => ({ apiClient: { get: api.get, post: vi.fn() } }))

import {
  adminCards,
  enabledModules,
  homeSlots,
  installModuleRoutes,
  MODULES,
  navEntries,
  profileCards,
  type AppModule,
  type ProfilePlacement,
  type Viewer,
} from '@/modules/registry'
import { visitors } from '@/modules/visitors'
import { useConfigStore } from '@/stores/config'

const on = { visitors: { enabled: true } } as unknown as PublicConfig
const off = { visitors: { enabled: false } } as unknown as PublicConfig

const fake = (id: string, enabled: boolean, cards: string[] = []): AppModule => ({
  id,
  enabled: () => enabled,
  routes: [{ path: `/${id}`, name: id, component: { render: () => null } }],
  adminCards: cards.map((perm, i) => ({
    id: `${id}-${i}`,
    permission: perm,
    load: () => Promise.resolve({}),
  })),
})

/** A signed-in member who holds every permission, and a visitor holding none. */
const ALL: Viewer = { signedIn: true, can: () => true }
const NOBODY_SIGNED_IN: Viewer = { signedIn: false, can: () => false }

const bareRouter = () =>
  createRouter({
    history: createMemoryHistory(),
    routes: [{ path: '/', name: 'home', component: { render: () => null } }],
  })

beforeEach(() => {
  setActivePinia(createPinia())
  api.get.mockReset()
  vi.spyOn(console, 'log').mockImplementation(() => {})
  vi.spyOn(console, 'error').mockImplementation(() => {})
})

afterEach(() => {
  vi.restoreAllMocks()
})

describe('the registry', () => {
  it('installs the routes of enabled modules only', () => {
    const router = bareRouter()
    const added = installModuleRoutes(router, null, [fake('a', true), fake('b', false)])
    expect(added).toEqual(['a'])
    expect(router.hasRoute('a')).toBe(true)
    expect(router.hasRoute('b')).toBe(false)
  })

  it('installs each route once, however often it is asked', () => {
    const router = bareRouter()
    const mods = [fake('a', true)]
    installModuleRoutes(router, null, mods)
    expect(installModuleRoutes(router, null, mods)).toEqual([])
    expect(router.getRoutes().filter((r) => r.name === 'a')).toHaveLength(1)
  })

  it('refuses a module route without a name, which it could not add only once', () => {
    const nameless: AppModule = {
      id: 'x',
      enabled: () => true,
      routes: [{ path: '/x', component: { render: () => null } }],
    }
    expect(() => installModuleRoutes(bareRouter(), null, [nameless])).toThrow(/string name/)
  })

  it('gives the dashboard the cards of enabled modules that this member may see', () => {
    const mods = [
      fake('a', true, ['admin.access', 'staff.access']),
      fake('b', false, ['staff.access']),
    ]
    const staff = (p: string) => p === 'staff.access'
    expect(adminCards(null, staff, mods).map((c) => c.id)).toEqual(['a-1'])
    expect(adminCards(null, () => true, mods).map((c) => c.id)).toEqual(['a-0', 'a-1'])
    expect(adminCards(null, () => false, mods)).toEqual([])
  })

  it("gives one place on the profile the enabled modules' cards for it, in module order", () => {
    const withProfile = (id: string, enabled: boolean, places: ProfilePlacement[]): AppModule => ({
      ...fake(id, enabled),
      profileCards: places.map((placement, i) => ({
        id: `${id}-${i}`,
        placement,
        load: () => Promise.resolve({}),
      })),
    })
    const mods = [
      withProfile('b', true, ['body', 'lead']),
      withProfile('a', true, ['body']),
      withProfile('off', false, ['lead', 'body']),
      fake('none', true),
    ]
    expect(profileCards(null, 'body', mods).map((c) => c.id)).toEqual(['b-0', 'a-0'])
    expect(profileCards(null, 'lead', mods).map((c) => c.id)).toEqual(['b-1'])
  })

  it('gives the navigation the entries of enabled modules that this member may see', () => {
    const withNav = (
      id: string,
      enabled: boolean,
      perms: Array<string | undefined>
    ): AppModule => ({
      ...fake(id, enabled),
      navEntries: perms.map((permission, i) => ({
        id: `${id}-${i}`,
        label: id,
        to: `/${id}`,
        routeName: id,
        permission,
      })),
    })
    const mods = [
      withNav('b', true, [undefined, 'staff.access']),
      withNav('a', true, ['admin.access']),
      withNav('off', false, [undefined]),
    ]
    const staff = (p: string) => p === 'staff.access'
    expect(navEntries(null, { signedIn: true, can: staff }, mods).map((e) => e.id)).toEqual([
      'b-0',
      'b-1',
    ])
    expect(navEntries(null, NOBODY_SIGNED_IN, mods).map((e) => e.id)).toEqual(['b-0'])
    expect(navEntries(null, ALL, mods).map((e) => e.id)).toEqual(['b-0', 'b-1', 'a-0'])
  })

  it("leaves out an entry the server's config does not put in the navigation", () => {
    const m: AppModule = {
      ...fake('m', true),
      navEntries: [
        { id: 'always', label: 'A', to: '/a', routeName: 'm' },
        { id: 'if-asked', label: 'B', to: '/b', routeName: 'm', shown: (c) => c !== null },
      ],
    }
    expect(navEntries(null, ALL, [m]).map((e) => e.id)).toEqual(['always'])
    const someConfig = {} as PublicConfig
    expect(navEntries(someConfig, ALL, [m]).map((e) => e.id)).toEqual(['always', 'if-asked'])
  })

  it('keeps a signed-in entry from a visitor, whatever they could otherwise see', () => {
    const m: AppModule = {
      ...fake('m', true),
      navEntries: [
        { id: 'open', label: 'O', to: '/o', routeName: 'm' },
        { id: 'members', label: 'M', to: '/m', routeName: 'm', signedIn: true },
      ],
    }
    const visitor: Viewer = { signedIn: false, can: () => true }
    expect(navEntries(null, visitor, [m]).map((e) => e.id)).toEqual(['open'])
    expect(navEntries(null, { signedIn: true, can: () => false }, [m]).map((e) => e.id)).toEqual([
      'open',
      'members',
    ])
  })

  it('gives the home page the sections of enabled modules, in module order', () => {
    const withHome = (id: string, enabled: boolean): AppModule => ({
      ...fake(id, enabled),
      homeSlots: [{ id, load: () => Promise.resolve({}) }],
    })
    const mods = [
      withHome('b', true),
      withHome('off', false),
      withHome('a', true),
      fake('none', true),
    ]
    expect(homeSlots(null, mods).map((s) => s.id)).toEqual(['b', 'a'])
  })

  it('keeps module order', () => {
    expect(enabledModules(null, [fake('b', true), fake('a', true)]).map((m) => m.id)).toEqual([
      'b',
      'a',
    ])
  })
})

describe('the visitors module', () => {
  it('is on exactly when the server says so', () => {
    expect(visitors.enabled(on)).toBe(true)
    expect(visitors.enabled(off)).toBe(false)
    expect(visitors.enabled(null)).toBe(false)
  })

  it('owns the kiosk, the documents and the visits, and a card for admins', () => {
    expect(visitors.routes.map((r) => r.path).sort()).toEqual([
      '/admin/visitors',
      '/admin/visitors/visits',
      '/admin/visitors/visits/:id',
      '/visitor-kiosk',
    ])
    expect(visitors.adminCards?.map((c) => [c.id, c.permission])).toEqual([
      ['visitors', 'admin.access'],
    ])
  })
})

// Written out here rather than read off the modules, so the table is the
// check: each module, the config flag that switches it (`block` for a block's
// own `enabled`, `block.flag` for a flag inside one), the pages it owns,
// and what it adds to the dashboard, the profile, the navigation and the home
// page. An empty list means the module adds none.
interface Expected {
  key: string
  paths: string[]
  cards: string[]
  profile: Array<[string, ProfilePlacement]>
  nav: Array<[string, string]>
  home: string[]
}
const NONE = { cards: [], profile: [], nav: [], home: [] }
const EXPECTED: Record<string, Expected> = {
  calendar: {
    ...NONE,
    key: 'calendar',
    paths: ['/events'],
    nav: [['Events', '/events']],
    home: ['events'],
  },
  wiki: {
    key: 'pages.wiki_enabled',
    paths: ['/wiki/:slug(.*)*'],
    ...NONE,
    cards: ['wiki'],
    nav: [['Wiki', '/wiki']],
  },
  cmi5: {
    key: 'cmi5',
    paths: ['/modules', '/modules/:auId/play', '/admin/cmi5'],
    ...NONE,
    nav: [
      ['My Modules', '/modules'],
      ['Training Modules', '/admin/cmi5'],
    ],
  },
  site: {
    key: 'pages.site_enabled',
    paths: ['/page/:slug(.*)*'],
    ...NONE,
    cards: ['site'],
    nav: [['Pages', '/page']],
  },
  groupsio: {
    key: 'groupsio',
    paths: ['/admin/groupsio'],
    ...NONE,
    cards: ['groupsio'],
    profile: [['mailing-list', 'body']],
  },
  membership: {
    key: 'membership',
    paths: ['/admin/membership', '/onboarding'],
    ...NONE,
    cards: ['membership'],
    profile: [['membership', 'body']],
  },
  'tool-billing': {
    key: 'tool_billing',
    paths: ['/admin/tool-billing'],
    ...NONE,
    cards: ['tool-billing'],
    profile: [['tool-billing', 'body']],
  },
  visitors: {
    key: 'visitors',
    paths: [
      '/admin/visitors',
      '/admin/visitors/visits',
      '/admin/visitors/visits/:id',
      '/visitor-kiosk',
    ],
    ...NONE,
    cards: ['visitors'],
    profile: [['visitor-pass', 'lead']],
  },
}

/**
 * A config with each module in the table switched by `on`, every block
 * present. The pages links are set to show, so a nav entry's absence is its
 * module's switch.
 */
function configWith(on: (key: string) => boolean): PublicConfig {
  const config: Record<string, Record<string, unknown>> = {
    pages: { wiki_link: 'Both', site_link: 'Both' },
  }
  for (const e of Object.values(EXPECTED)) {
    const [block = e.key, flag = 'enabled'] = e.key.split('.')
    config[block] = { ...config[block], [flag]: on(e.key) }
  }
  return config as unknown as PublicConfig
}

/** A config with only `key` switched on. */
const onlyOn = (key: string | null) => configWith((k) => k === key)

/** A config with every module in the table switched on. */
const onlyOnAll = () => configWith(() => true)

describe('the modules', () => {
  it('are the ones this table expects, and no others', () => {
    expect(MODULES.map((m) => m.id).sort()).toEqual(Object.keys(EXPECTED).sort())
  })

  it.each(Object.entries(EXPECTED))(
    '%s is switched by its own config block and no other',
    (id, { key }) => {
      const m = MODULES.find((x) => x.id === id)
      expect(m?.enabled(onlyOn(key))).toBe(true)
      expect(m?.enabled(onlyOn(null))).toBe(false)
      for (const other of Object.values(EXPECTED).filter((e) => e.key !== key)) {
        expect(m?.enabled(onlyOn(other.key))).toBe(false)
      }
    }
  )

  it.each(Object.entries(EXPECTED))(
    '%s owns its pages, and adds what the table says and nothing else',
    (id, { paths, cards, profile, nav, home }) => {
      const m = MODULES.find((x) => x.id === id)
      expect(m?.routes.map((r) => r.path).sort()).toEqual([...paths].sort())
      expect((m?.adminCards ?? []).map((c) => c.id)).toEqual(cards)
      expect((m?.profileCards ?? []).map((c) => [c.id, c.placement])).toEqual(profile)
      expect((m?.navEntries ?? []).map((e) => [e.label, e.to])).toEqual(nav)
      expect((m?.homeSlots ?? []).map((s) => s.id)).toEqual(home)
    }
  )

  it('gives My Modules to anyone signed in, and Training Modules to admins, in their menu', () => {
    const config = onlyOn('cmi5')
    const member: Viewer = { signedIn: true, can: (p) => p === 'member.access' }
    // A newcomer holds no permissions at all, and still has modules to take.
    const newcomer: Viewer = { signedIn: true, can: () => false }
    const admin: Viewer = { signedIn: true, can: (p) => p === 'admin.access' }
    const entries = (v: Viewer) => navEntries(config, v).map((e) => [e.label, e.menu ?? 'main'])
    expect(entries(NOBODY_SIGNED_IN)).toEqual([])
    expect(entries(newcomer)).toEqual([['My Modules', 'main']])
    expect(entries(member)).toEqual([['My Modules', 'main']])
    expect(entries(admin)).toEqual([
      ['My Modules', 'main'],
      ['Training Modules', 'admin'],
    ])
  })

  it('puts only Events in the footer', () => {
    const all = navEntries(onlyOnAll(), ALL)
    expect(all.filter((e) => e.footer).map((e) => e.label)).toEqual(['Events'])
  })

  it.each([
    ['Navigation', true],
    ['Both', true],
    ['HomePage', false],
    ['None', false],
  ])('shows the wiki and site entries with the link set to %s: %s', (link, shown) => {
    const config = {
      ...onlyOnAll(),
      pages: { wiki_enabled: true, site_enabled: true, wiki_link: link, site_link: link },
    }
    const labels = navEntries(config, ALL).map((e) => e.label)
    expect(labels.includes('Wiki')).toBe(shown)
    expect(labels.includes('Pages')).toBe(shown)
  })

  it('decides the wiki and site entries each by its own link', () => {
    const config = {
      ...onlyOnAll(),
      pages: { wiki_enabled: true, site_enabled: true, wiki_link: 'Both', site_link: 'None' },
    }
    const labels = navEntries(config, ALL).map((e) => e.label)
    expect(labels).toContain('Wiki')
    expect(labels).not.toContain('Pages')
  })

  it("marks each navigation entry active on its own module's route", () => {
    for (const m of MODULES) {
      const names = m.routes.map((r) => r.name)
      for (const e of m.navEntries ?? []) expect(names).toContain(e.routeName)
    }
  })

  it('puts the profile body in the order membership, tool billing, mailing list', () => {
    // The order the profile had before its cards came from modules.
    const all = onlyOnAll()
    expect(profileCards(all, 'body').map((c) => c.id)).toEqual([
      'membership',
      'tool-billing',
      'mailing-list',
    ])
    expect(profileCards(all, 'lead').map((c) => c.id)).toEqual(['visitor-pass'])
  })

  it('never share an id, which would add one and drop the other', () => {
    const names = MODULES.flatMap((m) => m.routes.map((r) => r.name))
    const cards = MODULES.flatMap((m) => (m.adminCards ?? []).map((c) => c.id))
    const profile = MODULES.flatMap((m) => (m.profileCards ?? []).map((c) => c.id))
    const nav = MODULES.flatMap((m) => (m.navEntries ?? []).map((e) => e.id))
    const home = MODULES.flatMap((m) => (m.homeSlots ?? []).map((s) => s.id))
    for (const ids of [names, cards, profile, nav, home]) {
      expect(new Set(ids).size).toBe(ids.length)
    }
  })
})

describe("the config store's first load", () => {
  it('sends one request for every caller that waits on it', async () => {
    api.get.mockResolvedValue({ success: true, data: on })
    const store = useConfigStore()
    await Promise.all([store.ensureLoaded(), store.ensureLoaded()])
    await store.ensureLoaded()
    expect(api.get).toHaveBeenCalledTimes(1)
    expect(store.config).toEqual(on)
  })

  it('asks again after a load that brought nothing', async () => {
    api.get.mockRejectedValueOnce(new Error('offline'))
    api.get.mockResolvedValueOnce({ success: true, data: on })
    const store = useConfigStore()
    await store.ensureLoaded()
    expect(store.config).toBeNull()
    await store.ensureLoaded()
    expect(api.get).toHaveBeenCalledTimes(2)
    expect(store.config).toEqual(on)
  })
})
