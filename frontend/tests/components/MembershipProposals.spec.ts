// Tier 2: MembershipProposals (cutover todo 4).
//
// The admin's list of role changes the membership system held for them, and
// the two modes that decide what it holds. Under test: each proposal is shown
// as the change it is; Apply and Dismiss call through for that proposal and
// the list is reloaded either way (the server closes one that no longer
// fits); a refusal is shown; the rules load for everyone and for each way a
// member arrives, Save sends only the rows that changed, each whole, and is
// only offered once something changed; people with rules of their own are
// listed.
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

const automation = (over: Record<string, unknown> = {}) => ({
  everyone: { grant: 'automatic', removal: 'automatic' },
  checkout: { grant: 'inherit', removal: 'inherit' },
  import: { grant: 'inherit', removal: 'shadow' },
  people: [],
  ...over,
})

beforeEach(() => {
  vi.clearAllMocks()
  api.listProposals.mockReturnValue(ok(list()))
  api.automation.mockReturnValue(ok(automation()))
  api.applyProposal.mockReturnValue(ok(null))
  api.dismissProposal.mockReturnValue(ok(null))
  api.setAutomation.mockImplementation(
    ({ scope, grant, removal }: { scope: string; grant: string; removal: string }) =>
      ok(automation({ [scope]: { grant, removal } }))
  )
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

  it('offers no save when the settings never loaded, so defaults cannot overwrite them', async () => {
    api.automation.mockReturnValue(fail('Failed to load the automation settings'))
    const w = await mounted()
    // The page drew, with the load's refusal -- so the button's state is this case's.
    expect(w.find('[role="alert"]').text()).toContain('automation settings')
    expect(w.find('.save-automation').attributes('disabled')).toBeDefined()
    await w.find('.save-automation').trigger('click')
    await flushPromises()
    expect(api.setAutomation).not.toHaveBeenCalled()
  })

  it('loads each row, and saves only the rows that changed, each whole', async () => {
    const w = await mounted()
    const sel = (row: string, kind: string) =>
      w.find(`.automation-${row} .automation-${kind}`).element as HTMLSelectElement
    expect(sel('everyone', 'grant').value).toBe('automatic')
    expect(sel('import', 'grant').value).toBe('inherit')
    expect(sel('import', 'removal').value).toBe('shadow')
    expect(sel('checkout', 'removal').value).toBe('inherit')
    // Everyone has nothing to inherit from; the groups do.
    expect(w.find('.automation-everyone option[value="inherit"]').exists()).toBe(false)
    expect(w.find('.automation-import option[value="inherit"]').exists()).toBe(true)
    expect(w.find('.save-automation').attributes('disabled')).toBeDefined()
    await w.find('.automation-import .automation-grant').setValue('shadow')
    expect(w.find('.save-automation').attributes('disabled')).toBeUndefined()
    await w.find('.save-automation').trigger('click')
    await flushPromises()
    expect(api.setAutomation).toHaveBeenCalledTimes(1)
    expect(api.setAutomation).toHaveBeenCalledWith({
      scope: 'import',
      grant: 'shadow',
      removal: 'shadow',
    })
    expect(w.find('.save-automation').attributes('disabled')).toBeDefined()
  })

  it('lists the people who have rules of their own', async () => {
    api.automation.mockReturnValue(
      ok(
        automation({
          people: [
            {
              user_id: 'u-9',
              full_name: 'Ida Imported',
              email: 'ida@example.invalid',
              grant: 'inherit',
              removal: 'automatic',
            },
          ],
        })
      )
    )
    const w = await mounted()
    const row = w.find('.automation-person')
    expect(row.text()).toContain('Ida Imported')
    expect(row.text()).toContain('lapsed: make the change')
    expect(row.text()).toContain('paid: as their group')
  })
})
