import { beforeEach, describe, expect, it, vi } from 'vitest'
import { createPinia, setActivePinia } from 'pinia'

// The guard only reads the auth store; the API is never reached because the
// store is marked initialized before each navigation.
vi.mock('@/utils/api', () => ({ apiClient: { get: vi.fn(), post: vi.fn() } }))

import router from '@/router'
import { useAuthStore } from '@/stores/auth'
import type { User } from '@/types'

/**
 * The route guard (#301): a route asks for a permission, never a role name.
 * Until #301 it compared role names on a five-rung map of its own, and a
 * route asking for a role the map did not know -- a typo, a renamed tier --
 * resolved to level 0 and admitted everyone. A permission nobody holds now
 * admits nobody.
 *
 * What this does not prove: that the server refuses the same caller. The
 * page's API routes are gated server-side, which the contract and roles
 * tiers assert; this is only about what the client opens.
 */
function signIn(permissions: string[], role = 'whatever-it-is-called') {
  const auth = useAuthStore()
  auth.user = { id: 'u', username: 'u', email: 'u@e.invalid', full_name: 'U', role } as User
  auth.permissions = permissions
  auth.initialized = true
}

async function land(path: string): Promise<string> {
  await router.push(path)
  return router.currentRoute.value.path
}

beforeEach(async () => {
  setActivePinia(createPinia())
  // Start every case from a page no guard touches.
  useAuthStore().initialized = true
  await router.push('/')
})

describe('the route guard', () => {
  it('opens an admin page to a holder of admin.access, whatever their role is called', async () => {
    signIn(['member.access', 'staff.access', 'admin.access'], 'trustee')
    expect(await land('/admin/rbac')).toBe('/admin/rbac')
  })

  it('sends a staff holder home from an admin page, and opens a staff page to them', async () => {
    signIn(['member.access', 'staff.access'])
    expect(await land('/admin/rbac')).toBe('/')
    expect(await land('/admin/roster')).toBe('/admin/roster')
  })

  // The Users page is retired into the roster: an old link or bookmark lands
  // there, under the roster's own guard, and a member profile by id still opens.
  it('sends /users to the roster, and keeps the roster guard on the way', async () => {
    signIn(['member.access', 'staff.access'])
    expect(await land('/users')).toBe('/admin/roster')
    expect(await land('/users/abc')).toBe('/users/abc')
    signIn(['member.access'])
    expect(await land('/users')).toBe('/')
  })

  it('reads no role name: "admin" with no permissions opens nothing', async () => {
    signIn([], 'admin')
    expect(await land('/admin/rbac')).toBe('/')
    expect(await land('/admin/roster')).toBe('/')
  })

  it('every guarded route names a permission the server defines', () => {
    // A typo here would now lock everyone out rather than let everyone in;
    // either way it is a bug, so the vocabulary is pinned.
    const asked = new Set(
      router
        .getRoutes()
        .map((r) => r.meta.requiredPermission as string | undefined)
        .filter((p): p is string => !!p)
    )
    expect([...asked].sort()).toEqual(['admin.access', 'staff.access'])
  })
})
