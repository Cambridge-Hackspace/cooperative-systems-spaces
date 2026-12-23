// Tier 2: MembershipProposals (cutover todo 4).
//
// The admin's list of role changes the membership system held for them, and
// the two modes that decide what it holds. Under test: each proposal is shown
// as the change it is; Apply and Dismiss call through for that proposal and
// the list is reloaded either way (the server closes one that no longer
// fits); a refusal is shown; the modes load, and Save sends both and is only
// offered once something changed.
//
// What this does NOT prove: that a held change is held, or that Apply makes
// it. The e2e proposals driver carries that against a running server.

import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'

const api = vi.hoisted(() => ({
  listProposals: vi.fn(),
  applyProposal: vi.fn(),
  dismissProposal: vi.fn(),
  automation: vi.fn(),
  setAutomation: vi.fn(),
}))
vi.mock('@/utils/api', () => ({ membershipAdminApi: api }))

import MembershipProposals from '@/components/MembershipProposals.vue'

const ok = <T>(data: T) => Promise.resolve({ success: true, data })
const fail = (error: string) => Promise.resolve({ success: false, error })

const proposal = (over: Record<string, unknown> = {}) => ({
  id: 'pr-1',
  user_id: 'u-1',
  user_name: 'Linda Lapsed',
  user_email: 'linda@example.invalid',
  change: 'tier',
  kind: 'removal',
  from_role: 'active',
  to_role: 'historical',
  reason: 'dues are not covered',
  status: 'open',
  first_seen_at: '2026-12-20T09:30:00Z',
  last_seen_at: '2026-12-22T09:30:00Z',
  resolved_at: null,
  ...over,
})

const list = () => [
  proposal(),
  proposal({
    id: 'pr-2',
    user_name: 'Gus Grant',
    change: 'plan_role',
    kind: 'grant',
    from_role: null,
    to_role: 'wood-shop',
    reason: 'their plan gives it',
  }),
  proposal({
    id: 'pr-3',
    user_name: 'Rita Removed',
    change: 'plan_role',
    kind: 'removal',
    from_role: 'storage',
    to_role: null,
    reason: 'they are not enrolled',
  }),
]

beforeEach(() => {
  vi.clearAllMocks()
  api.listProposals.mockReturnValue(ok(list()))
  api.automation.mockReturnValue(ok({ grant: 'automatic', removal: 'shadow' }))
  api.applyProposal.mockReturnValue(ok(null))
  api.dismissProposal.mockReturnValue(ok(null))
  api.setAutomation.mockImplementation((body: unknown) => ok(body))
})

async function mounted() {
  const w = mount(MembershipProposals)
  await flushPromises()
  return w
}

describe('MembershipProposals', () => {
  it('lists the open proposals, each as the change it is', async () => {
    const w = await mounted()
    expect(api.listProposals).toHaveBeenCalledWith('open')
    const rows = w.findAll('.proposal')
    expect(rows).toHaveLength(3)
    expect(rows[0].text()).toContain('Linda Lapsed')
    expect(rows[0].text()).toContain('dues are not covered')
    expect(rows.map((r) => r.find('.proposal-change').text())).toEqual([
      'Tier active → historical',
      'Give wood-shop',
      'Take back storage',
    ])
  })

  it('says when nothing is waiting', async () => {
    api.listProposals.mockReturnValue(ok([]))
    const w = await mounted()
    expect(w.find('.no-proposals').exists()).toBe(true)
    expect(w.find('.proposal').exists()).toBe(false)
  })

  it('applies the proposal it is pressed on, and reloads', async () => {
    const w = await mounted()
    api.listProposals.mockReturnValue(ok(list().slice(1)))
    await w.findAll('.apply-proposal')[0].trigger('click')
    await flushPromises()
    expect(api.applyProposal).toHaveBeenCalledWith('pr-1')
    expect(api.dismissProposal).not.toHaveBeenCalled()
    expect(w.text()).toContain('Applied: Tier active → historical for Linda Lapsed.')
    expect(w.findAll('.proposal')).toHaveLength(2)
    expect(w.emitted('changed')).toHaveLength(1)
  })

  it('dismisses the proposal it is pressed on', async () => {
    const w = await mounted()
    await w.findAll('.dismiss-proposal')[1].trigger('click')
    await flushPromises()
    expect(api.dismissProposal).toHaveBeenCalledWith('pr-2')
    expect(api.applyProposal).not.toHaveBeenCalled()
    expect(w.text()).toContain('Dismissed: Give wood-shop for Gus Grant.')
  })

  it('shows a refusal, and still reloads the list', async () => {
    const w = await mounted()
    api.applyProposal.mockReturnValue(fail('This change no longer fits (their tier is now staff)'))
    api.listProposals.mockReturnValue(ok(list().slice(1)))
    await w.findAll('.apply-proposal')[0].trigger('click')
    await flushPromises()
    expect(w.find('[role="alert"]').text()).toContain('their tier is now staff')
    expect(api.listProposals).toHaveBeenCalledTimes(2)
    expect(w.findAll('.proposal')).toHaveLength(2)
    expect(w.emitted('changed')).toBeUndefined()
  })

  it('loads the modes, and saves both once one changed', async () => {
    const w = await mounted()
    const grant = w.find('.automation-grant').element as HTMLSelectElement
    const removal = w.find('.automation-removal').element as HTMLSelectElement
    expect(grant.value).toBe('automatic')
    expect(removal.value).toBe('shadow')
    expect(w.find('.save-automation').attributes('disabled')).toBeDefined()
    await w.find('.automation-grant').setValue('off')
    expect(w.find('.save-automation').attributes('disabled')).toBeUndefined()
    await w.find('.save-automation').trigger('click')
    await flushPromises()
    expect(api.setAutomation).toHaveBeenCalledWith({ grant: 'off', removal: 'shadow' })
    expect(w.find('.save-automation').attributes('disabled')).toBeDefined()
  })
})
