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
  installModuleRoutes,
  MODULES,
  type AppModule,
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
// check: each module, the config block that switches it, the pages it owns
// and its dashboard card.
const EXPECTED: Record<string, { key: string; paths: string[]; card: string }> = {
  groupsio: { key: 'groupsio', paths: ['/admin/groupsio'], card: 'groupsio' },
  membership: { key: 'membership', paths: ['/admin/membership'], card: 'membership' },
  'tool-billing': { key: 'tool_billing', paths: ['/admin/tool-billing'], card: 'tool-billing' },
  visitors: {
    key: 'visitors',
    paths: [
      '/admin/visitors',
      '/admin/visitors/visits',
      '/admin/visitors/visits/:id',
      '/visitor-kiosk',
    ],
    card: 'visitors',
  },
}

/** A config with only `key` switched on, every other module's block present and off. */
function onlyOn(key: string | null): PublicConfig {
  const blocks = Object.fromEntries(
    Object.values(EXPECTED).map((e) => [e.key, { enabled: e.key === key }])
  )
  return blocks as unknown as PublicConfig
}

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

  it.each(Object.entries(EXPECTED))('%s owns its pages and its card', (id, { paths, card }) => {
    const m = MODULES.find((x) => x.id === id)
    expect(m?.routes.map((r) => r.path).sort()).toEqual([...paths].sort())
    expect(m?.adminCards?.map((c) => c.id)).toEqual([card])
  })

  it('never share a route name or a card id, which would add one and drop the other', () => {
    const names = MODULES.flatMap((m) => m.routes.map((r) => r.name))
    const cards = MODULES.flatMap((m) => (m.adminCards ?? []).map((c) => c.id))
    expect(new Set(names).size).toBe(names.length)
    expect(new Set(cards).size).toBe(cards.length)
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
