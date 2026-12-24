// Tier 2: SignedCopyView (#296).
//
// What a member signed, as it was. Under test: the version's own text is shown
// (not the current one's), a typed signature shows the typed name, a drawn one
// fetches the drawing, a superseded version says so, and a refusal (which the
// server words as "not found" for someone else's) is shown as such.

import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'

const api = vi.hoisted(() => ({ signedCopy: vi.fn() }))
const drawing = vi.hoisted(() => vi.fn())
vi.mock('@/utils/api', () => ({ memberDocumentsApi: api, signatureDrawingUrl: drawing }))
vi.mock('vue-router', () => ({ useRoute: () => ({ params: { id: 'sig-1' } }) }))

import SignedCopyView from '@/views/SignedCopyView.vue'

const ok = <T>(data: T) => Promise.resolve({ success: true, data })

function copy(over: Record<string, unknown> = {}, sig: Record<string, unknown> = {}) {
  return {
    user_id: 'u-1',
    html: '<p>Version two wording</p>',
    has_drawing: false,
    current: true,
    signature: {
      id: 'sig-1',
      document_id: 'd-1',
      version_id: 'v-2',
      version: 2,
      title: 'Liability waiver',
      sha256: 'a'.repeat(64),
      method: 'typed',
      typed_name: 'Ada Okafor',
      signed_at: '2026-12-20T10:00:00Z',
      ...sig,
    },
    ...over,
  }
}

beforeEach(() => {
  vi.clearAllMocks()
  drawing.mockResolvedValue('blob:drawn')
})

describe('SignedCopyView', () => {
  it('shows the version as signed, and the typed name', async () => {
    api.signedCopy.mockReturnValue(ok(copy()))
    const w = mount(SignedCopyView)
    await flushPromises()
    expect(api.signedCopy).toHaveBeenCalledWith('sig-1')
    expect(w.find('.signed-title').text()).toBe('Liability waiver')
    expect(w.find('article').html()).toContain('Version two wording')
    expect(w.find('.signed-typed').text()).toContain('Ada Okafor')
    expect(w.find('.not-current').exists()).toBe(false)
    expect(drawing).not.toHaveBeenCalled()
  })

  it('fetches and shows a drawn signature', async () => {
    api.signedCopy.mockReturnValue(
      ok(copy({ has_drawing: true }, { method: 'drawn', typed_name: null }))
    )
    const w = mount(SignedCopyView)
    await flushPromises()
    expect(drawing).toHaveBeenCalledWith('sig-1')
    expect(w.find('.signed-drawn img').attributes('src')).toBe('blob:drawn')
  })

  it('says when a newer version has been published', async () => {
    api.signedCopy.mockReturnValue(ok(copy({ current: false })))
    const w = mount(SignedCopyView)
    await flushPromises()
    expect(w.find('.not-current').exists()).toBe(true)
  })

  it('shows a refusal', async () => {
    api.signedCopy.mockReturnValue(
      Promise.resolve({ success: false, error: 'Signature not found' })
    )
    const w = mount(SignedCopyView)
    await flushPromises()
    expect(w.find('[role="alert"]').text()).toContain('not found')
  })
})
