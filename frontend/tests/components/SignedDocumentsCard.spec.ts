// Tier 2: SignedDocumentsCard (#296). The caller's own signatures, or a given
// member's; nothing is shown when there are none or they cannot be read.

import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'

const api = vi.hoisted(() => ({ mine: vi.fn(), ofMember: vi.fn() }))
vi.mock('@/utils/api', () => ({ memberDocumentsApi: api }))

import SignedDocumentsCard from '@/components/SignedDocumentsCard.vue'

const stubs = { RouterLink: { props: ['to'], template: '<a :href="to"><slot /></a>' } }
const row = {
  id: 'sig-1',
  title: 'Liability waiver',
  version: 3,
  method: 'typed',
  signed_at: '2026-12-20T10:00:00Z',
}

beforeEach(() => vi.clearAllMocks())

describe('SignedDocumentsCard', () => {
  it('lists the caller’s own signatures with links to their copies', async () => {
    api.mine.mockResolvedValue({ success: true, data: [row] })
    const w = mount(SignedDocumentsCard, { global: { stubs } })
    await flushPromises()
    expect(api.ofMember).not.toHaveBeenCalled()
    expect(w.find('a.signed-row').attributes('href')).toBe('/signatures/sig-1')
    expect(w.text()).toContain('version 3')
  })

  it('reads a given member’s when told whose', async () => {
    api.ofMember.mockResolvedValue({ success: true, data: [row] })
    mount(SignedDocumentsCard, { props: { userId: 'u-9' }, global: { stubs } })
    await flushPromises()
    expect(api.ofMember).toHaveBeenCalledWith('u-9')
  })

  it('shows nothing when there are none, or they cannot be read', async () => {
    api.mine.mockResolvedValue({ success: false, error: 'nope' })
    const w = mount(SignedDocumentsCard, { global: { stubs } })
    await flushPromises()
    expect(w.find('[data-testid="signed-documents"]').exists()).toBe(false)
  })
})
