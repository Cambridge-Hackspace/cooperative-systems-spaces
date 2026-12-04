// Tier 2: a member's visitor pass on their profile (#256, part 4b).
//
// What a reader could get wrong by assuming: that the pass can be seen again
// (it is shown once, from the response that made it -- CS:S keeps only its
// hash), and that making a new one leaves the old one working (it does not).

import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'

const api = vi.hoisted(() => ({ mine: vi.fn(), issue: vi.fn(), revoke: vi.fn() }))
vi.mock('@/utils/api', () => ({ visitorPassApi: api }))
vi.mock('qrcode', () => ({
  default: { toDataURL: vi.fn((text: string) => Promise.resolve(`data:qr,${text}`)) },
}))

import VisitorPassCard from '@/components/VisitorPassCard.vue'

beforeEach(() => {
  for (const m of Object.values(api)) m.mockReset()
})

const mountIt = async () => {
  const w = mount(VisitorPassCard)
  await flushPromises()
  return w
}

describe('VisitorPassCard', () => {
  it('says there is no pass, and makes one, shown once as a QR code', async () => {
    api.mine.mockResolvedValue({ success: true, data: { active: false, issued_at: null } })
    api.issue.mockResolvedValue({
      success: true,
      data: { pass: 'csspass:SECRET', issued_at: '2026-12-05T00:00:00Z' },
    })
    const w = await mountIt()
    expect(w.find('[data-test="pass-none"]').exists()).toBe(true)
    await w.get('[data-test="pass-issue"]').trigger('click')
    await flushPromises()
    expect(w.get('[data-test="pass-shown"] img').attributes('src')).toBe('data:qr,csspass:SECRET')
    expect(w.get('[data-test="pass-shown"]').text()).toContain('shown once')
  })

  it('says when the pass was made, and does not show it again', async () => {
    api.mine.mockResolvedValue({
      success: true,
      data: { active: true, issued_at: '2026-12-01T00:00:00Z' },
    })
    const w = await mountIt()
    expect(w.get('[data-test="pass-active"]').text()).toContain('You have a pass')
    expect(w.find('img').exists()).toBe(false)
    expect(w.get('[data-test="pass-issue"]').text()).toContain('old one stops working')
  })

  it('stops a pass working', async () => {
    api.mine.mockResolvedValue({
      success: true,
      data: { active: true, issued_at: '2026-12-01T00:00:00Z' },
    })
    api.revoke.mockResolvedValue({ success: true, data: { revoked: 1 } })
    const w = await mountIt()
    await w.get('[data-test="pass-revoke"]').trigger('click')
    await flushPromises()
    expect(api.revoke).toHaveBeenCalled()
    expect(w.find('[data-test="pass-none"]').exists()).toBe(true)
  })

  it('says why no pass was made', async () => {
    api.mine.mockResolvedValue({ success: true, data: { active: false, issued_at: null } })
    api.issue.mockResolvedValue({ success: false, error: 'Confirm your email first' })
    const w = await mountIt()
    await w.get('[data-test="pass-issue"]').trigger('click')
    await flushPromises()
    expect(w.get('[data-test="pass-error"]').text()).toContain('Confirm your email')
    expect(w.find('[data-test="pass-shown"]').exists()).toBe(false)
  })
})
