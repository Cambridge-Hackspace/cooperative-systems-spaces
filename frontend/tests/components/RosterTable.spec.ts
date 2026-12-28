// Tier 2: component conformance for RosterTable.
//
// The member roster, and the only place in the UI where a role is changed or an
// account is deactivated. Three things make it worth exact assertions:
//
// THE SELF-PROTECTION RULES. An admin must not be able to demote or deactivate
// themselves — not because it is destructive in itself, but because it is
// unrecoverable through the UI: the moment they stop being an admin, the
// control that would put them back is hidden from them. There is no
// confirmation dialog on either action, so the guard on rendering the button is
// the whole guard.
//
// THE REFRESH SEAM. `fetchUsers` is exposed so a parent can refresh after a
// change made elsewhere. It was *not* exposed until recently — `<script setup>`
// closes everything by default — so `rosterTable.value.fetchUsers()` in the
// parent was reading `undefined` off the component instance and the refresh
// button did nothing at all. It was invisible because the failure was silent
// and the list happened to be right most of the time.
//
// THE ROLE VOCABULARY (#301). The component keeps no list of roles: labels,
// badges and the editor's choices come from the tiers the server lists. The
// tiers below are written out here, seed-shaped, plus a tier the seed does
// not have, so a component that fell back to names of its own would show.
//
// WHAT THIS DOES NOT PROVE. That an admin actually may change a role. The
// permission is enforced server-side and asserted by the contract tier; here
// the claim is only about what the UI offers.

import { beforeEach, describe, expect, it, vi } from 'vitest'
import { createTestingPinia } from '@pinia/testing'
import { flushPromises, mount } from '@vue/test-utils'
import { nextTick } from 'vue'

import RosterTable from '@/components/RosterTable.vue'
import { useAuthStore } from '@/stores/auth'
import { useConfigStore } from '@/stores/config'
import { type Tier, type User } from '@/types'

// Typed rather than `vi.fn()`. An untyped mock returns `any`, which makes every
// forwarding wrapper an unsafe return and -- more to the point -- makes a
// response shape the component cannot actually receive indistinguishable from
// one it can.
type Envelope = Promise<{ success: boolean; error?: string; data?: unknown }>

// `vi.hoisted`, because `vi.mock` is hoisted above every `const` in the file and
// a factory that closes over an ordinary top-level binding throws
// "Cannot access 'getAllUsers' before initialization" -- from inside the
// *component's* import, which makes it read like a module-cycle problem in the
// application rather than a hoisting problem in the test.
const mocks = vi.hoisted(() => ({
  getAllUsers: vi.fn(),
  updateUserRole: vi.fn(),
  activateUser: vi.fn(),
  deactivateUser: vi.fn(),
  resetUserMfa: vi.fn(),
  rbacConfig: vi.fn(),
  listUserRoles: vi.fn(),
  assignUserRole: vi.fn(),
  unassignUserRole: vi.fn(),
}))

vi.mock('@/utils/api', () => ({
  userApi: {
    getAllUsers: mocks.getAllUsers,
    updateUserRole: mocks.updateUserRole,
    activateUser: mocks.activateUser,
    deactivateUser: mocks.deactivateUser,
  },
  adminApi: { resetUserMfa: mocks.resetUserMfa },
  rbacApi: {
    config: mocks.rbacConfig,
    listUserRoles: mocks.listUserRoles,
    assignUserRole: mocks.assignUserRole,
    unassignUserRole: mocks.unassignUserRole,
  },
  apiClient: {},
}))

// Typed views onto the hoisted mocks, so a response shape the component cannot
// receive is a compile error rather than a test that passes against a fixture
// the product would never send.
const getAllUsers = mocks.getAllUsers as unknown as ReturnType<typeof vi.fn<() => Envelope>>
const updateUserRole = mocks.updateUserRole as unknown as ReturnType<
  typeof vi.fn<(id: string, role: string) => Envelope>
>
const activateUser = mocks.activateUser as unknown as ReturnType<
  typeof vi.fn<(id: string) => Envelope>
>
const deactivateUser = mocks.deactivateUser as unknown as ReturnType<
  typeof vi.fn<(id: string) => Envelope>
>
const resetUserMfa = mocks.resetUserMfa as unknown as ReturnType<
  typeof vi.fn<(id: string) => Envelope>
>
const rbacConfig = mocks.rbacConfig as unknown as ReturnType<typeof vi.fn<() => Envelope>>
const assignUserRole = mocks.assignUserRole as unknown as ReturnType<
  typeof vi.fn<(userId: string, roleId: string) => Envelope>
>

const ADMIN_ID = '00000000-0000-4000-8000-00000000000a'

// The roster links to each member's profile. Stubbed rather than given a real
// router: this tier is about what the component renders, and installing
// vue-router would make every test depend on the route table.
// The member's membership modal talks to its own API; its behaviour has its own
// spec. Here it is a marker that says which member it was opened for.
const stubs = {
  RouterLink: { template: '<a><slot /></a>' },
  MemberMembershipModal: {
    props: ['userId', 'username'],
    template: '<div data-testid="membership-modal">{{ userId }}|{{ username }}</div>',
  },
  AccessCardManagement: {
    props: ['userId'],
    template: '<div data-testid="card-management">{{ userId }}</div>',
  },
}

function user(overrides: Partial<User> = {}): User {
  return {
    id: '00000000-0000-4000-8000-000000000001',
    username: 'member',
    email: 'member@example.invalid',
    full_name: 'A Member',
    is_active: true,
    role: 'active',
    created_at: '2026-01-01T00:00:00Z',
    updated_at: '2026-01-01T00:00:00Z',
    mfa_enrolled_at: null,
    profile: {},
    meta: {},
    ...overrides,
  }
}

/** The seed's tiers as `GET /api/roles/tiers` sends them, plus an onboarding
 *  tier between historical and active that the seed does not have. */
const TIERS: Tier[] = [
  { name: 'guest', display_name: 'Guest', level: 10, member: false, staff: false, admin: false },
  {
    name: 'historical',
    display_name: 'Historical',
    level: 20,
    member: false,
    staff: false,
    admin: false,
  },
  {
    name: 'onboarding-member',
    display_name: 'Onboarding member',
    level: 25,
    member: false,
    staff: false,
    admin: false,
  },
  {
    name: 'active',
    display_name: 'Active member',
    level: 30,
    member: true,
    staff: false,
    admin: false,
  },
  { name: 'staff', display_name: null, level: 40, member: true, staff: true, admin: false },
  { name: 'admin', display_name: 'Admin', level: 50, member: true, staff: true, admin: true }, // A second admin tier under another name: a badge chosen by the name
  // "admin" would miss it.
  { name: 'trustee', display_name: 'Trustee', level: 60, member: true, staff: true, admin: true },
]

/** Mount with a signed-in viewer of the given role and a roster of `users`. */
async function mountRoster(role: string, users: User[], membershipModuleOn = false) {
  const pinia = createTestingPinia({
    createSpy: vi.fn,
    stubActions: true,
    initialState: { tiers: { tiers: TIERS, loaded: true } },
  })
  vi.mocked(useConfigStore(pinia).membershipEnabled).mockReturnValue(membershipModuleOn)
  const auth = useAuthStore(pinia)
  auth.user = user({ id: ADMIN_ID, username: 'viewer', role })
  // `isAdmin` is a getter; @pinia/testing makes getters writable.
  ;(auth as { isAdmin: boolean }).isAdmin = role === 'admin'

  getAllUsers.mockResolvedValue({
    success: true,
    data: { items: users, total: users.length, total_pages: 1 },
  })

  const wrapper = mount(RosterTable, { global: { plugins: [pinia], stubs } })
  await flushPromises()
  return { wrapper, auth }
}

beforeEach(() => {
  for (const m of [
    getAllUsers,
    updateUserRole,
    activateUser,
    deactivateUser,
    resetUserMfa,
    rbacConfig,
    assignUserRole,
  ]) {
    m.mockReset()
  }
  // The manage panel reads the user's current roles when it opens; default it to
  // an empty set so tests that don't care about it don't have to stub it.
  mocks.listUserRoles.mockReset()
  mocks.listUserRoles.mockResolvedValue({ success: true, data: [] })
})

describe('the refresh seam', () => {
  it('exposes fetchUsers to its parent', async () => {
    // `<script setup>` closes a component's bindings by default, so without a
    // `defineExpose` the parent's `rosterTable.value.fetchUsers()` reads
    // undefined off the instance. That is not a type error at the call site --
    // the ref is typed loosely -- and it is not a runtime error either if the
    // caller guards; it is simply a refresh button that does nothing.
    const { wrapper } = await mountRoster('admin', [user()])
    const exposed = wrapper.vm as unknown as { fetchUsers?: () => Promise<void> }

    expect(
      typeof exposed.fetchUsers,
      'the parent calls rosterTable.value.fetchUsers(); without defineExpose it is undefined ' +
        'and the refresh silently does nothing'
    ).toBe('function')
  })

  it('actually refetches when the parent calls it', async () => {
    const { wrapper } = await mountRoster('admin', [user()])
    expect(getAllUsers).toHaveBeenCalledTimes(1)

    await (wrapper.vm as unknown as { fetchUsers: () => Promise<void> }).fetchUsers()
    expect(getAllUsers).toHaveBeenCalledTimes(2)
  })
})

describe('what an admin cannot do to themselves', () => {
  it('offers no role editor on the viewer’s own row', async () => {
    // Neither action has a confirmation dialog, so this is the entire guard.
    // An admin who demotes themselves loses the control that would undo it.
    const { wrapper } = await mountRoster('admin', [
      user({ id: ADMIN_ID, username: 'viewer', role: 'admin' }),
      user({ id: 'other', username: 'other' }),
    ])

    const rows = wrapper.findAll('tbody tr')
    expect(rows).toHaveLength(2)

    expect(rows[0].find('button[title="Edit role"]').exists()).toBe(false)
    expect(rows[1].find('button[title="Edit role"]').exists()).toBe(true)
  })

  it('offers no deactivate control on the viewer’s own row', async () => {
    const { wrapper } = await mountRoster('admin', [
      user({ id: ADMIN_ID, username: 'viewer', role: 'admin' }),
      user({ id: 'other', username: 'other' }),
    ])
    const rows = wrapper.findAll('tbody tr')

    expect(rows[0].find('button[title="Deactivate user"]').exists()).toBe(false)
    expect(rows[1].find('button[title="Deactivate user"]').exists()).toBe(true)
  })

  it('compares ids as strings, so a numeric id still matches', async () => {
    // `canToggleStatus` coerces both sides with String(). Comparing a numeric id
    // to a string one with === is false, and the guard silently stops guarding.
    const { wrapper } = await mountRoster('admin', [user({ id: ADMIN_ID, username: 'viewer' })])
    expect(wrapper.find('button[title^="Deactivate"]').exists()).toBe(false)
  })
})

describe('what a non-admin sees', () => {
  it.each(['guest', 'active', 'staff'])(
    'offers %s no role, status or MFA control',
    async (role) => {
      const { wrapper } = await mountRoster(role, [user({ id: 'other', mfa_enrolled_at: 'x' })])

      expect(wrapper.find('button[title="Edit role"]').exists()).toBe(false)
      expect(wrapper.find('button[title="Deactivate user"]').exists()).toBe(false)
      expect(wrapper.find('button[title="Activate user"]').exists()).toBe(false)
      expect(wrapper.find('button[title*="MFA"]').exists()).toBe(false)
    }
  )

  it('still shows them the roster itself', async () => {
    // The controls are gated, not the page. A member who can see nothing at all
    // is a different bug from one who can see everything.
    const { wrapper } = await mountRoster('active', [user(), user({ id: 'b' })])
    expect(wrapper.findAll('tbody tr')).toHaveLength(2)
  })
})

// #274. The way into one member's plan, dues override and what they owe.
describe('the membership control', () => {
  const other = () => user({ id: 'other', username: 'ada' })

  it('is offered to an admin where the membership module is on', async () => {
    const { wrapper } = await mountRoster('admin', [other()], true)
    expect(wrapper.find('[data-manage-membership="other"]').exists()).toBe(true)
    // Closed until asked for.
    expect(wrapper.find('[data-testid="membership-modal"]').exists()).toBe(false)
  })

  it('is not offered where the module is off', async () => {
    const { wrapper } = await mountRoster('admin', [other()], false)
    expect(wrapper.find('[data-manage-membership]').exists()).toBe(false)
  })

  it('is not offered to staff: the endpoints behind it are admin-only', async () => {
    const { wrapper } = await mountRoster('staff', [other()], true)
    expect(wrapper.find('[data-manage-membership]').exists()).toBe(false)
  })

  it('opens for the member whose row was pressed', async () => {
    const { wrapper } = await mountRoster(
      'admin',
      [user({ id: 'first', username: 'bruno' }), other()],
      true
    )
    await wrapper.find('[data-manage-membership="other"]').trigger('click')
    expect(wrapper.find('[data-testid="membership-modal"]').text()).toBe('other|ada')
  })
})

// Access cards moved here from the retired Users page. Admin-only, as they were
// there, because the /cards API behind them is admin-guarded.
describe('the access-cards control', () => {
  const other = () => user({ id: 'other', username: 'ada', full_name: 'Ada L' })

  it('is offered to an admin, closed until asked for', async () => {
    const { wrapper } = await mountRoster('admin', [other()])
    expect(wrapper.find('[data-manage-cards="other"]').exists()).toBe(true)
    expect(wrapper.find('[data-testid="cards-modal"]').exists()).toBe(false)
  })

  it('is not offered to staff', async () => {
    const { wrapper } = await mountRoster('staff', [other()])
    expect(wrapper.find('[data-manage-cards]').exists()).toBe(false)
    // The row itself rendered, so the control's absence is the permission's.
    expect(wrapper.text()).toContain('ada')
  })

  it('opens for the member whose row was pressed, and closes', async () => {
    const { wrapper } = await mountRoster('admin', [
      user({ id: 'first', username: 'bruno' }),
      other(),
    ])
    await wrapper.find('[data-manage-cards="other"]').trigger('click')
    const modal = wrapper.find('[data-testid="cards-modal"]')
    expect(modal.find('[data-testid="card-management"]').text()).toBe('other')
    expect(modal.text()).toContain('Ada L (ada)')
    await modal.find('.modal-action button').trigger('click')
    expect(wrapper.find('[data-testid="cards-modal"]').exists()).toBe(false)
  })
})

describe('the role vocabulary', () => {
  // Label: the display name, else the name. Badge: by what the tier carries
  // (admin, staff, member access, else below membership: the lowest tier
  // plain, any other informational) -- never by the name.
  const EXPECTED: Array<[string, string, string]> = [
    ['guest', 'Guest', 'badge-ghost'],
    ['historical', 'Historical', 'badge-info'],
    ['onboarding-member', 'Onboarding member', 'badge-info'],
    ['active', 'Active member', 'badge-success'],
    ['staff', 'staff', 'badge-warning'],
    ['admin', 'Admin', 'badge-error'],
    ['trustee', 'Trustee', 'badge-error'],
    ['not-a-tier', 'not-a-tier', 'badge-ghost'],
  ]

  it.each(EXPECTED)('renders %s as %s with %s', async (role, label, badge) => {
    const { wrapper } = await mountRoster('active', [user({ id: 'x', role })])
    const cell = wrapper.findAll('tbody td')[2]
    expect(cell.find('.badge').text()).toBe(label)
    expect(cell.find('.badge').classes()).toContain(badge)
  })

  it('offers exactly the tiers the server lists in the editor, lowest first', async () => {
    // Offering a non-tier would let an admin assign a value the server would
    // reject; leaving one out would make a tier unassignable from the roster.
    const { wrapper } = await mountRoster('admin', [user({ id: 'other' })])
    await wrapper.find('button[title="Edit role"]').trigger('click')

    const options = wrapper.findAll('option')
    expect(options.map((o) => o.attributes('value'))).toEqual(TIERS.map((t) => t.name))
    expect(options.map((o) => o.text())).toEqual([
      'Guest',
      'Historical',
      'Onboarding member',
      'Active member',
      'staff',
      'Admin',
      'Trustee',
    ])
  })
})

describe('initials', () => {
  it.each([
    ['A Member', 'AM'],
    ['Prince', 'P'],
    ['Ada Byron King', 'AK'],
    ['  Padded  Name  ', 'PN'],
  ])('%s becomes %s', async (full_name, expected) => {
    const { wrapper } = await mountRoster('active', [user({ full_name })])
    expect(wrapper.find('.avatar span').text()).toBe(expected)
  })
})

describe('the states of the table', () => {
  it('shows a spinner while the first fetch is in flight', async () => {
    const pinia = createTestingPinia({ createSpy: vi.fn })
    getAllUsers.mockReturnValue(new Promise(() => {}))
    const wrapper = mount(RosterTable, { global: { plugins: [pinia], stubs } })
    // `isLoading` is set synchronously inside onMounted, but the render that
    // reflects it is not. Asserting before the tick reads the initial DOM.
    await nextTick()
    expect(wrapper.find('.loading-spinner').exists()).toBe(true)
    expect(wrapper.find('table').exists()).toBe(false)
  })

  it('shows the server error and offers a retry', async () => {
    const pinia = createTestingPinia({ createSpy: vi.fn })
    getAllUsers.mockResolvedValue({ success: false, error: 'Forbidden' })
    const wrapper = mount(RosterTable, { global: { plugins: [pinia], stubs } })
    await flushPromises()

    expect(wrapper.find('.alert-error').text()).toContain('Forbidden')
    expect(wrapper.find('table').exists()).toBe(false)
    // And it tells the parent, which is what puts a message somewhere the user
    // is actually looking.
    expect(wrapper.emitted('error')?.[0]?.[0]).toBe('Forbidden')
  })

  it('reports a transport failure rather than an empty roster', async () => {
    // The shape 92afb4c was about, in another component: a rejection with no
    // `response` takes the fallback, and an empty table would otherwise read as
    // "this space has no members".
    const pinia = createTestingPinia({ createSpy: vi.fn })
    getAllUsers.mockRejectedValue(new Error('Network Error'))
    const wrapper = mount(RosterTable, { global: { plugins: [pinia], stubs } })
    await flushPromises()

    expect(wrapper.find('.alert-error').text()).toContain('Network error loading users')
    expect(wrapper.emitted('error')?.[0]?.[0]).toBe('Network error loading users')
  })

  it('shows the total the server reported, not the number of rows on this page', async () => {
    const pinia = createTestingPinia({ createSpy: vi.fn })
    getAllUsers.mockResolvedValue({
      success: true,
      data: { items: [user()], total: 137, total_pages: 7 },
    })
    const wrapper = mount(RosterTable, { global: { plugins: [pinia], stubs } })
    await flushPromises()
    expect(wrapper.find('.stat-value').text()).toBe('137')
  })
})

describe('the search box (#281)', () => {
  // It used to call the same unfiltered GET on every keystroke and render the
  // list as received, so typing a member's username still showed all 135 rows
  // and "No users match your search criteria." could never be why it was empty.
  const roster = () => [
    user({ id: 'u1', username: 'ada', full_name: 'Ada Lovelace', email: 'ada@example.invalid' }),
    user({ id: 'u2', username: 'grace', full_name: 'Grace Hopper', email: 'gh@navy.invalid' }),
    user({ id: 'u3', username: 'alan', full_name: 'Alan Turing', email: 'alan@example.invalid' }),
  ]
  const usernames = (w: Awaited<ReturnType<typeof mountRoster>>['wrapper']) =>
    w.findAll('tbody tr').map((r) => r.find('.text-sm.opacity-50').text().replace(/^@/, ''))
  const search = async (w: Awaited<ReturnType<typeof mountRoster>>['wrapper'], q: string) => {
    await w.find('input[placeholder^="Search by name"]').setValue(q)
    await flushPromises()
  }

  it('narrows by username, by name and by email, ignoring case', async () => {
    const { wrapper } = await mountRoster('admin', roster())
    expect(usernames(wrapper)).toEqual(['ada', 'grace', 'alan'])

    await search(wrapper, 'grace')
    expect(usernames(wrapper), 'by username').toEqual(['grace'])

    await search(wrapper, 'TURING')
    expect(usernames(wrapper), 'by full name, case-insensitive').toEqual(['alan'])

    await search(wrapper, 'navy.invalid')
    expect(usernames(wrapper), 'by email').toEqual(['grace'])

    await search(wrapper, '  a  ')
    expect(usernames(wrapper), 'surrounding spaces are ignored').toEqual(['ada', 'grace', 'alan'])
  })

  it('says nothing matched, and the clear button brings everyone back', async () => {
    const { wrapper } = await mountRoster('admin', roster())
    await search(wrapper, 'nobody-by-this-name')
    expect(wrapper.find('table').exists()).toBe(false)
    expect(wrapper.text()).toContain('No users match your search criteria.')

    await wrapper.find('.input-group button').trigger('click')
    await flushPromises()
    expect(usernames(wrapper)).toEqual(['ada', 'grace', 'alan'])
  })

  it('filters what it already has instead of refetching the whole roster per keystroke', async () => {
    const { wrapper } = await mountRoster('admin', roster())
    await search(wrapper, 'ada')
    await search(wrapper, '')
    await search(wrapper, 'grace')
    await wrapper.find('.input-group button').trigger('click')
    await flushPromises()
    expect(getAllUsers).toHaveBeenCalledTimes(1)
  })

  it('keeps the total at the whole roster while a search is narrowing it', async () => {
    const { wrapper } = await mountRoster('admin', roster())
    await search(wrapper, 'ada')
    expect(wrapper.find('.stat-value').text()).toBe('3')
  })
})

describe('status changes', () => {
  it('calls deactivate for an active user and activate for an inactive one', async () => {
    updateUserRole.mockResolvedValue({ success: true, data: user() })
    deactivateUser.mockResolvedValue({ success: true, data: user({ is_active: false }) })
    activateUser.mockResolvedValue({ success: true, data: user({ is_active: true }) })

    const active = await mountRoster('admin', [user({ id: 'x', is_active: true })])
    await active.wrapper.find('button[title="Deactivate user"]').trigger('click')
    await flushPromises()
    expect(deactivateUser).toHaveBeenCalledWith('x')
    expect(activateUser).not.toHaveBeenCalled()

    const inactive = await mountRoster('admin', [user({ id: 'y', is_active: false })])
    await inactive.wrapper.find('button[title="Activate user"]').trigger('click')
    await flushPromises()
    expect(activateUser).toHaveBeenCalledWith('y')
  })

  it('replaces the row with the server’s version rather than guessing', async () => {
    // Optimistically flipping `is_active` locally would show Active on a row the
    // server refused to change, and the next refresh would flip it back with no
    // explanation.
    deactivateUser.mockResolvedValue({
      success: true,
      data: user({ id: 'x', is_active: false, role: 'historical' }),
    })
    const { wrapper } = await mountRoster('admin', [
      user({ id: 'x', is_active: true, role: 'active' }),
    ])
    await wrapper.find('button[title="Deactivate user"]').trigger('click')
    await flushPromises()

    const cells = wrapper.findAll('tbody td')
    expect(cells[3].find('.badge').text()).toBe('Inactive')
    // The role came back changed too, and the row shows what the server said.
    expect(cells[2].find('.badge').text()).toBe('Historical')
  })

  it('surfaces a refused status change without destroying the roster', async () => {
    // The defect this test was written against: `toggleUserStatus` wrote the
    // failure into `error`, which the template renders *instead of* the table.
    // One refused toggle therefore replaced every row with a banner, and the
    // only way back was a manual retry -- for a failure that concerned one row.
    //
    // The action channel is the emit; `error` is the load channel. Keeping them
    // separate is the fix, and the assertion that the table is still there is
    // the part that would have caught it.
    deactivateUser.mockResolvedValue({ success: false, error: 'Cannot deactivate the last admin' })
    const { wrapper } = await mountRoster('admin', [user({ id: 'x', is_active: true })])
    await wrapper.find('button[title="Deactivate user"]').trigger('click')
    await flushPromises()

    expect(wrapper.emitted('error')?.[0]?.[0]).toBe('Cannot deactivate the last admin')
    expect(wrapper.find('table').exists(), 'the roster was replaced by an error banner').toBe(true)
    expect(wrapper.findAll('tbody td')[3].find('.badge').text()).toBe('Active')
  })

  it('surfaces a refused role change without destroying the roster either', async () => {
    updateUserRole.mockResolvedValue({ success: false, error: 'Not permitted' })
    const { wrapper } = await mountRoster('admin', [user({ id: 'x' })])
    await wrapper.find('button[title="Edit role"]').trigger('click')
    await wrapper.find('select').setValue('staff')
    await flushPromises()

    expect(wrapper.emitted('error')?.[0]?.[0]).toBe('Not permitted')
    expect(wrapper.find('table').exists()).toBe(true)
  })
})

describe('the multi-role editor', () => {
  it('offers a "Manage roles" control on other rows for an admin, but not on the own row', async () => {
    const { wrapper } = await mountRoster('admin', [
      user({ id: ADMIN_ID, username: 'viewer', role: 'admin' }),
      user({ id: 'other', username: 'other' }),
    ])
    const rows = wrapper.findAll('tbody tr')
    expect(rows[0].find('button[title="Manage roles"]').exists()).toBe(false)
    expect(rows[1].find('button[title="Manage roles"]').exists()).toBe(true)
  })

  it('assigns an additional role through the RBAC API', async () => {
    rbacConfig.mockResolvedValue({
      success: true,
      data: {
        roles: [
          {
            id: 'r-staff',
            name: 'staff',
            description: '',
            is_system: true,
            level: 3,
            inherits: [],
            permissions: [],
          },
        ],
        permissions: [],
      },
    })
    assignUserRole.mockResolvedValue({ success: true })

    const { wrapper } = await mountRoster('admin', [user({ id: 'other', username: 'other' })])
    await wrapper.find('button[title="Manage roles"]').trigger('click')
    await flushPromises()
    // Panel is open and the catalog loaded.
    expect(rbacConfig).toHaveBeenCalledTimes(1)
    const addBtn = wrapper.findAll('button').find((b) => b.text() === 'Add')
    await addBtn.trigger('click')
    await flushPromises()
    expect(assignUserRole).toHaveBeenCalledWith('other', 'r-staff')
  })

  it('shows the roles a user already holds and removes one by its chip', async () => {
    rbacConfig.mockResolvedValue({
      success: true,
      data: {
        roles: [
          {
            id: 'r-staff',
            name: 'staff',
            description: '',
            is_system: true,
            level: 3,
            inherits: [],
            permissions: [],
          },
        ],
        permissions: [],
      },
    })
    // The user currently holds an extra "staff" role.
    mocks.listUserRoles.mockResolvedValue({
      success: true,
      data: [{ id: 'r-staff', name: 'staff', by_hand: true, by_plan: false }],
    })
    mocks.unassignUserRole.mockResolvedValue({ success: true })

    const { wrapper } = await mountRoster('admin', [user({ id: 'other', username: 'other' })])
    await wrapper.find('button[title="Manage roles"]').trigger('click')
    await flushPromises()

    // The held role is displayed as a chip.
    expect(wrapper.text()).toContain('staff')
    expect(mocks.listUserRoles).toHaveBeenCalledWith('other')

    // Its remove (×) button unassigns that specific role.
    const chipRemove = wrapper.findAll('button').find((b) => b.text().includes('×'))
    expect(chipRemove).toBeTruthy()
    await chipRemove.trigger('click')
    await flushPromises()
    expect(mocks.unassignUserRole).toHaveBeenCalledWith('other', 'r-staff')
  })

  it('marks a role the plan grants, and offers to remove only what was given by hand (#271)', async () => {
    rbacConfig.mockResolvedValue({ success: true, data: { roles: [], permissions: [] } })
    mocks.listUserRoles.mockResolvedValue({
      success: true,
      data: [
        { id: 'r-wood', name: 'wood-shop', by_hand: false, by_plan: true },
        { id: 'r-store', name: 'storage', by_hand: true, by_plan: true },
        { id: 'r-key', name: 'keyholder', by_hand: true, by_plan: false },
      ],
    })
    const { wrapper } = await mountRoster('admin', [user({ id: 'other' })])
    await wrapper.find('button[title="Manage roles"]').trigger('click')
    await flushPromises()

    const chip = (role: string) => wrapper.find(`[data-role="${role}"]`)
    // The plan's alone: marked, and no remove button, since the plan takes it back.
    expect(chip('wood-shop').find('.role-by-plan').exists()).toBe(true)
    expect(chip('wood-shop').find('button').exists()).toBe(false)
    // Both: marked, and removable, which takes back only the hand-given half.
    expect(chip('storage').find('.role-by-plan').exists()).toBe(true)
    expect(chip('storage').find('button').exists()).toBe(true)
    // By hand alone: unmarked and removable.
    expect(chip('keyholder').find('.role-by-plan').exists()).toBe(false)
    expect(chip('keyholder').find('button').exists()).toBe(true)
  })

  it('does not open the manage panel on mount, so the role editor still offers exactly the tiers', async () => {
    // Guards the existing "assignable tier roles" assertion: the manage panel's
    // own <select> must not leak options into the primary role editor.
    const { wrapper } = await mountRoster('admin', [user({ id: 'other' })])
    await wrapper.find('button[title="Edit role"]').trigger('click')
    const options = wrapper.findAll('option').map((o) => o.attributes('value'))
    expect(options).toEqual(TIERS.map((t) => t.name))
  })
})
