// The member's own profile draws its feature cards from the modules (#306).
//
// The visitor pass, membership, tool billing and mailing list cards each show
// on the member's own profile when the server has their module on, and not
// otherwise; none of them shows on someone else's profile. They used to be
// hand-placed in ProfileView, each behind its own `...Enabled` flag -- a gate
// no spec held, though MailingListCard.spec named this one as its keeper.
//
// The cards themselves are stood in for: each stand-in carries its own name,
// so the test also proves the module loads the card it says it does. What the
// cards show is each card's own spec.
//
// What this does not prove: that the server refuses a disabled module's API.

import { describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { createTestingPinia } from '@pinia/testing'

vi.mock('@/utils/api', () => ({
  apiClient: { get: vi.fn().mockResolvedValue({ success: false }) },
  mfaApi: { status: vi.fn().mockResolvedValue({ success: false }) },
}))

// Which profile is open: the route's userId, 'me' or another member's id.
const route = vi.hoisted(() => ({ params: { userId: 'me' } }))
vi.mock('vue-router', async (importOriginal) => {
  const actual = await importOriginal<typeof import('vue-router')>()
  return { ...actual, useRoute: () => route }
})

// Hoisted with the mocks that use it. `__esModule` is what tells
// defineAsyncComponent to take the default export rather than the module.
const standIn = vi.hoisted(() => async (name: string) => {
  const { h } = await import('vue')
  return { __esModule: true, default: { name, render: () => h('div', { 'data-test': name }) } }
})
vi.mock('@/components/MembershipCard.vue', () => standIn('MembershipCard'))
vi.mock('@/components/ToolBillingCard.vue', () => standIn('ToolBillingCard'))
vi.mock('@/components/MailingListCard.vue', () => standIn('MailingListCard'))
vi.mock('@/components/VisitorPassCard.vue', () => standIn('VisitorPassCard'))

import ProfileView from '@/views/ProfileView.vue'

// Card, the config block that switches it, and where it goes. Written out
// rather than read off the modules, so the table is the check.
const CARDS = [
  { card: 'MembershipCard', key: 'membership', place: 'body' },
  { card: 'ToolBillingCard', key: 'tool_billing', place: 'body' },
  { card: 'MailingListCard', key: 'groupsio', place: 'body' },
  { card: 'VisitorPassCard', key: 'visitors', place: 'lead' },
] as const

function modulesOn(...keys: string[]): Record<string, { enabled: boolean }> {
  return Object.fromEntries(CARDS.map((c) => [c.key, { enabled: keys.includes(c.key) }]))
}

const ME = { id: 'u1', username: 'ada', email: 'ada@e.invalid', role: 'member' }

async function profile(config: Record<string, unknown>, permissions = ['member.access']) {
  const w = mount(ProfileView, {
    global: {
      plugins: [
        createTestingPinia({
          createSpy: vi.fn,
          stubActions: false,
          initialState: {
            config: { config },
            auth: { user: ME, permissions },
          },
        }),
      ],
      stubs: {
        RouterLink: { props: ['to'], template: '<a :href="String(to)"><slot /></a>' },
        UserProfile: true,
        ThemePicker: true,
        InstanceQrCard: true,
        StripeCustomersCard: true,
        SignedDocumentsCard: { template: '<div data-test="SignedDocumentsCard"></div>' },
        EmailAddressesCard: { template: '<div data-test="EmailAddressesCard"></div>' },
      },
    },
  })
  await flushPromises()
  await vi.dynamicImportSettled()
  await flushPromises()
  return w
}

/** The data-test names of the stand-ins and markers, in page order. */
function order(w: Awaited<ReturnType<typeof profile>>): string[] {
  return w.findAll('[data-test]').map((e) => e.attributes('data-test') ?? '')
}

describe("the member's own profile", () => {
  it.each(CARDS)('shows $card when only its module is on', async (c) => {
    route.params.userId = 'me'
    const w = await profile(modulesOn(c.key))
    expect(w.find(`[data-test="${c.card}"]`).exists()).toBe(true)
    for (const other of CARDS.filter((o) => o.card !== c.card)) {
      expect(w.find(`[data-test="${other.card}"]`).exists()).toBe(false)
    }
  })

  it.each(CARDS)('leaves $card out when every module but its own is on', async (c) => {
    route.params.userId = 'me'
    const rest = CARDS.filter((o) => o.key !== c.key).map((o) => o.key)
    const w = await profile(modulesOn(...rest))
    expect(w.find(`[data-test="${c.card}"]`).exists()).toBe(false)
    // The others drew -- so this one's absence is its module's.
    for (const other of CARDS.filter((o) => o.key !== c.key)) {
      expect(w.find(`[data-test="${other.card}"]`).exists()).toBe(true)
    }
  })

  // Signed documents used to sit between membership and tool billing; the
  // modules' cards now come as one group, so it follows them.
  it('leads with the visitor pass, and puts the feature cards together below the account cards', async () => {
    route.params.userId = 'me'
    const w = await profile(modulesOn(...CARDS.map((c) => c.key)))
    expect(order(w)).toEqual([
      'VisitorPassCard',
      'EmailAddressesCard',
      'MembershipCard',
      'ToolBillingCard',
      'MailingListCard',
      'SignedDocumentsCard',
    ])
  })
})

describe("someone else's profile", () => {
  it('shows none of the module cards, even with every module on', async () => {
    route.params.userId = 'u2'
    // A manager's view, so the account's own cards still draw: the page
    // rendered for someone else, and only the module cards stayed out.
    const w = await profile(modulesOn(...CARDS.map((c) => c.key)), [
      'member.access',
      'users.manage',
    ])
    expect(order(w)).toEqual(['EmailAddressesCard'])
  })
})
