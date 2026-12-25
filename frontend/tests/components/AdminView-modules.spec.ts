// The admin dashboard draws its module cards from the registry (#306).
//
// The visitors card is the first module card: it shows when the server has
// visitors on and the member holds the card's permission, and not otherwise.
// It used to be a hand-placed block in AdminView behind `visitorsEnabled`.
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

async function dashboard(visitors: boolean, permissions: string[]) {
  const w = mount(AdminView, {
    global: {
      plugins: [
        createTestingPinia({
          createSpy: vi.fn,
          // Not stubbed: hasPermission is a function the auth store returns,
          // and a stub of it answers undefined, which hides every card.
          stubActions: false,
          initialState: {
            config: { config: { visitors: { enabled: visitors } } },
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
