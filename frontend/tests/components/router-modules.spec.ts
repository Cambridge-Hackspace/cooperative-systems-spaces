// The real router and its modules (#306): a disabled module's pages are not
// routes at all. Each case re-imports the router fresh, because it installs
// modules once per app, on its first navigation, and keeps that fact in module
// state. The registry and the config store's first load are
// tests/unit/modules.spec.ts.
//
// What this does not prove: that the server refuses a disabled module's API.
// That is the server's own gate.

import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { PublicConfig } from '@/stores/config'

const api = vi.hoisted(() => ({ get: vi.fn() }))
vi.mock('@/utils/api', () => ({ apiClient: { get: api.get, post: vi.fn() } }))

const on = { visitors: { enabled: true } } as unknown as PublicConfig
const off = { visitors: { enabled: false } } as unknown as PublicConfig

beforeEach(() => {
  api.get.mockReset()
  vi.spyOn(console, 'log').mockImplementation(() => {})
  vi.spyOn(console, 'error').mockImplementation(() => {})
})

afterEach(() => {
  vi.restoreAllMocks()
})

describe('the router', () => {
  // A fresh router, store and auth for each case: the router installs
  // modules on its first navigation and remembers that it has.
  async function freshApp(config: PublicConfig | null) {
    vi.resetModules()
    if (config) api.get.mockResolvedValue({ success: true, data: config })
    else api.get.mockRejectedValue(new Error('offline'))
    const pinia = (await import('pinia')).createPinia()
    ;(await import('pinia')).setActivePinia(pinia)
    const { useAuthStore } = await import('@/stores/auth')
    const auth = useAuthStore()
    auth.user = { id: 'u', username: 'u', email: 'u@e.invalid', full_name: 'U', role: 'x' } as never
    auth.permissions = ['member.access', 'staff.access', 'admin.access']
    auth.initialized = true
    const router = (await import('@/router')).default
    return router
  }

  async function land(path: string, config: PublicConfig | null) {
    const router = await freshApp(config)
    await router.push(path)
    return router.currentRoute.value
  }

  it("opens a module's page on a deep link when the module is on", async () => {
    const at = await land('/admin/visitors', on)
    expect(at.name).toBe('admin-visitors')
    expect(at.path).toBe('/admin/visitors')
  })

  it("sends a deep link to a disabled module's page to not-found", async () => {
    const at = await land('/admin/visitors', off)
    expect(at.name).toBe('not-found')
    expect(at.path).toBe('/admin/visitors')
  })

  it('keeps the query and the hash when it resolves the navigation again', async () => {
    const at = await land('/admin/visitors/visits?page=2#latest', on)
    expect(at.name).toBe('admin-visits')
    expect(at.query).toEqual({ page: '2' })
    expect(at.hash).toBe('#latest')
  })

  it('still opens the rest of the app when the config will not load', async () => {
    const at = await land('/admin/roster', null)
    expect(at.name).toBe('admin-roster')
    expect((await land('/visitor-kiosk', null)).name).toBe('not-found')
  })

  it("asks the module's routes for the same permissions as the rest", async () => {
    const router = await freshApp(on)
    await router.push('/')
    const asked = new Set(
      router
        .getRoutes()
        .map((r) => r.meta.requiredPermission as string | undefined)
        .filter((p): p is string => !!p)
    )
    expect(router.hasRoute('admin-visitors')).toBe(true)
    expect([...asked].sort()).toEqual(['admin.access', 'staff.access'])
  })
})

// Each module's admin page, by deep link, with only that module on and with
// every module but it on. Written out rather than read off the modules.
const PAGES = [
  { key: 'calendar', path: '/events', name: 'events' },
  { key: 'pages.wiki_enabled', path: '/wiki/Home', name: 'wiki' },
  { key: 'cmi5', path: '/modules', name: 'my-modules' },
  { key: 'cmi5', path: '/admin/cmi5', name: 'admin-cmi5' },
  { key: 'pages.site_enabled', path: '/page/about', name: 'site' },
  { key: 'groupsio', path: '/admin/groupsio', name: 'admin-groupsio' },
  { key: 'membership', path: '/admin/membership', name: 'admin-membership' },
  { key: 'membership', path: '/onboarding', name: 'onboarding' },
  { key: 'tool_billing', path: '/admin/tool-billing', name: 'admin-tool-billing' },
  { key: 'visitors', path: '/admin/visitors', name: 'admin-visitors' },
]

/** Only the modules named on: `block` for a block's `enabled`, `block.flag` for a flag in one. */
function modulesOn(...keys: string[]): PublicConfig {
  const config: Record<string, Record<string, unknown>> = {}
  for (const p of PAGES) {
    const [block = p.key, flag = 'enabled'] = p.key.split('.')
    config[block] = { ...config[block], [flag]: keys.includes(p.key) }
  }
  return config as unknown as PublicConfig
}

describe("each module's page", () => {
  async function landAt(path: string, config: PublicConfig) {
    vi.resetModules()
    api.get.mockResolvedValue({ success: true, data: config })
    const pinia = (await import('pinia')).createPinia()
    ;(await import('pinia')).setActivePinia(pinia)
    const { useAuthStore } = await import('@/stores/auth')
    const auth = useAuthStore()
    auth.user = { id: 'u', username: 'u', email: 'u@e.invalid', full_name: 'U', role: 'x' } as never
    auth.permissions = ['member.access', 'staff.access', 'admin.access']
    auth.initialized = true
    const router = (await import('@/router')).default
    await router.push(path)
    return router.currentRoute.value
  }

  it.each(PAGES)('$path opens when only its module is on', async (p) => {
    expect((await landAt(p.path, modulesOn(p.key))).name).toBe(p.name)
  })

  it.each(PAGES)('$path is not found when every module but its own is on', async (p) => {
    const rest = PAGES.filter((o) => o.key !== p.key).map((o) => o.key)
    expect((await landAt(p.path, modulesOn(...rest))).name).toBe('not-found')
  })
})
