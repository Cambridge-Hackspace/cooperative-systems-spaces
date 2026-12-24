import { beforeEach, describe, expect, it } from 'vitest'
import { createPinia, setActivePinia } from 'pinia'
import { useAuthStore } from '@/stores/auth'
import { isMfaChallenge, type User } from '@/types'

/**
 * What a signed-in user may reach is the permissions they hold (#301), never
 * a role name: a tier can be renamed or added without the client knowing.
 * The getters are the client's whole statement of "admin", "staff" and
 * "member", so each is pinned against the permission it reads.
 */
function signedInWith(permissions: string[], role = 'any-name-at-all') {
  const store = useAuthStore()
  // #135: being signed in is having a user; the session token is the server's
  // httpOnly cookie, not a store field.
  store.user = { id: 'u', username: 'u', email: 'u@e.com', full_name: 'U', role } as User
  store.permissions = permissions
  return store
}

beforeEach(() => setActivePinia(createPinia()))

describe('access getters', () => {
  const table: ReadonlyArray<[string[], boolean, boolean, boolean]> = [
    // permissions held, isAdmin, isStaff, isMember
    [[], false, false, false],
    [['member.access'], false, false, true],
    [['member.access', 'staff.access'], false, true, true],
    [['member.access', 'staff.access', 'admin.access'], true, true, true],
    // Each getter reads its own permission and nothing else.
    [['admin.access'], true, false, false],
    [['staff.access'], false, true, false],
  ]

  it('follow the permissions held, for every row', () => {
    for (const [perms, admin, staff, member] of table) {
      const store = signedInWith(perms)
      expect([store.isAdmin, store.isStaff, store.isMember], perms.join(',')).toEqual([
        admin,
        staff,
        member,
      ])
    }
  })

  it('ignore the role name entirely', () => {
    // The seed's names with no permissions grant nothing; an unfamiliar name
    // with them grants everything they say.
    for (const name of ['admin', 'staff', 'active']) {
      const store = signedInWith([], name)
      expect([store.isAdmin, store.isStaff, store.isMember], name).toEqual([false, false, false])
    }
    const renamed = signedInWith(['member.access', 'staff.access', 'admin.access'], 'trustee')
    expect([renamed.isAdmin, renamed.isStaff, renamed.isMember]).toEqual([true, true, true])
  })

  it('are all false with no user, whatever permissions linger', () => {
    const store = useAuthStore()
    store.permissions = ['admin.access', 'staff.access', 'member.access']
    store.user = null
    expect([store.isAdmin, store.isStaff, store.isMember]).toEqual([false, false, false])
  })

  // The old route guard mapped an unrecognized *required* role to level 0 and
  // admitted everyone. A permission nobody holds -- a typo included -- now
  // admits nobody.
  it('fail closed on a permission nobody holds', () => {
    const store = signedInWith(['member.access', 'staff.access', 'admin.access'])
    expect(store.hasPermission('admn.access')).toBe(false)
  })
})

describe('isAuthenticated', () => {
  it('follows the presence of a user', () => {
    // #135: the session token lives in an httpOnly cookie the SPA cannot read,
    // so there is no client-side token to gate on. "Signed in" is exactly
    // "/auth/me returned a user".
    const store = useAuthStore()
    store.user = null
    expect(store.isAuthenticated).toBe(false)

    store.user = { role: 'active' } as User
    expect(store.isAuthenticated).toBe(true)

    store.user = null
    expect(store.isAuthenticated).toBe(false)
  })
})

describe('isMfaChallenge', () => {
  it('is true only for an object carrying mfa_required === true', () => {
    expect(isMfaChallenge({ mfa_required: true })).toBe(true)
    expect(isMfaChallenge({ mfa_required: false })).toBe(false)
    // Deliberately strict: the string "true" is not a challenge. A login
    // response misread as a challenge would strand the user on an MFA prompt
    // they cannot satisfy.
    expect(isMfaChallenge({ mfa_required: 'true' })).toBe(false)
    expect(isMfaChallenge({})).toBe(false)
    expect(isMfaChallenge(null)).toBe(false)
    expect(isMfaChallenge(undefined)).toBe(false)
    expect(isMfaChallenge('mfa_required')).toBe(false)
    expect(isMfaChallenge(0)).toBe(false)
  })
})
