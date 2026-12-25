// The admin dashboard draws its module cards from the registry (#306).
//
// Each module card -- mailing list, membership, tool billing, visitors -- shows
// when the server has its module on and the member holds the card's
// permission, and not otherwise. They used to be hand-placed blocks in
// AdminView, each behind its own `...Enabled` flag.
//
// What this does not prove: the routes the card leads to. Those are
// tests/components/router-modules.spec.ts, and the browser tier's
// tests/e2e/modules.spec.ts drives both ways in a real browser.

import { describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { createTestingPinia } from '@pinia/testing'

vi.mock('@/utils/api', () => ({
  apiClient: { get: vi.fn(), post: vi.fn() },
  adminApi: {},
}))

import AdminView from '@/views/AdminView.vue'

const ADMIN = ['member.access', 'staff.access', 'admin.access']

// Card, the config block that switches it, and where its link goes. Written
// out rather than read off the modules, so the table is the check.
const CARDS = [
  { card: 'groupsio-card', key: 'groupsio', href: '/admin/groupsio' },
  { card: 'membership-card', key: 'membership', href: '/admin/membership' },
  { card: 'tool-billing-card', key: 'tool_billing', href: '/admin/tool-billing' },
  { card: 'visitors-card', key: 'visitors', href: '/admin/visitors' },
]

/** A config with only the modules named switched on. */
function modulesOn(...keys: string[]): Record<string, { enabled: boolean }> {
  return Object.fromEntries(CARDS.map((c) => [c.key, { enabled: keys.includes(c.key) }]))
}

async function dashboard(visitors: boolean, permissions: string[]) {
  return dashboardWith(modulesOn(...(visitors ? ['visitors'] : [])), permissions)
}

async function dashboardWith(config: Record<string, unknown>, permissions: string[]) {
  const w = mount(AdminView, {
    global: {
      plugins: [
        createTestingPinia({
          createSpy: vi.fn,
          // Not stubbed: hasPermission is a function the auth store returns,
          // and a stub of it answers undefined, which hides every card.
          stubActions: false,
          initialState: {
            config: { config },
            auth: { user: { id: 'u1', username: 'ada', role: 'trustee' }, permissions },
          },
        }),
      ],
      stubs: { RouterLink: { props: ['to'], template: '<a :href="to"><slot /></a>' } },
    },
  })
  // The card is loaded on demand, as a route loads its page: wait for the
  // import itself, then for Vue to draw what it brought.
  await flushPromises()
  await vi.dynamicImportSettled()
  await flushPromises()
  return w
}

describe("the admin dashboard's module cards", () => {
  it('shows the visitors card, leading to the visitor documents, when visitors is on', async () => {
    const w = await dashboard(true, ADMIN)
    const card = w.find('[data-test="visitors-card"]')
    expect(card.exists()).toBe(true)
    expect(card.find('a').attributes('href')).toBe('/admin/visitors')
  })

  it('leaves it out when visitors is off', async () => {
    const w = await dashboard(false, ADMIN)
    // The dashboard drew -- so the absence is the module's.
    expect(w.text()).toContain('Admin Dashboard')
    expect(w.find('[data-test="visitors-card"]').exists()).toBe(false)
  })

  // What this does not prove: the per-card permission filter. The dashboard's
  // grid already needs admin.access, which is the visitors card's permission
  // too, so a member without it sees no cards either way -- a mutant dropping
  // the filter is invisible here. The filter is the registry's, and
  // tests/unit/modules.spec.ts holds it with cards of differing permissions.
  it('shows no module card to a member who cannot open the dashboard', async () => {
    const w = await dashboard(true, ['member.access', 'staff.access'])
    expect(w.find('[data-test="visitors-card"]').exists()).toBe(false)
  })
})

describe('each module card', () => {
  it.each(CARDS)('$card shows, leading to $href, when only its module is on', async (c) => {
    const w = await dashboardWith(modulesOn(c.key), ADMIN)
    const card = w.find(`[data-test="${c.card}"]`)
    expect(card.exists()).toBe(true)
    expect(card.find('a').attributes('href')).toBe(c.href)
    // And it is alone: no other module's card came with it.
    for (const other of CARDS.filter((o) => o.card !== c.card)) {
      expect(w.find(`[data-test="${other.card}"]`).exists()).toBe(false)
    }
  })

  it.each(CARDS)('$card is absent when every module but its own is on', async (c) => {
    const rest = CARDS.filter((o) => o.key !== c.key).map((o) => o.key)
    const w = await dashboardWith(modulesOn(...rest), ADMIN)
    expect(w.find(`[data-test="${c.card}"]`).exists()).toBe(false)
    // The others drew -- so this one's absence is its module's.
    expect(w.findAll('[data-test$="-card"]')).toHaveLength(rest.length)
  })
})
