// Tier 2: the record of one visit (#256, part 6).
//
// What a reader could get wrong by assuming: that opening a visit shows its
// signature and photo (they load only when asked for, because every view is
// audited), and that a record is trustworthy as shown (it says so loudly when
// a document's digest no longer checks out).

import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'

const api = vi.hoisted(() => ({ list: vi.fn(), get: vi.fn(), hold: vi.fn(), release: vi.fn() }))
vi.mock('@/utils/api', () => ({ visitsApi: api }))
vi.mock('vue-router', async () => {
  const actual = await vi.importActual<Record<string, unknown>>('vue-router')
  return { ...actual, useRoute: () => ({ params: { id: 'v1' } }) }
})

import VisitRecordView from '@/views/VisitRecordView.vue'

const stubs = { 'router-link': { props: ['to'], template: '<a :href="to"><slot /></a>' } }
const agreement = (over: Record<string, unknown> = {}) => ({
  slug: 'waiver',
  version_id: 'ver2',
  version: 2,
  title: 'Liability waiver',
  kind: 'required',
  html: '<p>At your own risk.</p>',
  answer: 'agreed',
  sha256: 'a'.repeat(64),
  verified: true,
  ...over,
})
const record = (over: Record<string, unknown> = {}) => ({
  id: 'v1',
  created_at: '2026-12-04T10:00:00Z',
  kiosk_id: 'k1',
  kiosk: 'Front door',
  visitor_name: 'Ada Lovelace',
  email: 'ada@example.org',
  phone: null,
  minor: false,
  guardian_name: null,
  photo_status: 'taken',
  client_time: null,
  held_at: null,
  hold_reason: null,
  media_removed_at: null,
  agreements: [
    agreement(),
    agreement({
      slug: 'photos',
      version_id: 'p1',
      version: 1,
      title: 'Image consent',
      kind: 'choice',
      answer: 'no',
    }),
  ],
  media: ['signature', 'photo'],
  ...over,
})

beforeEach(() => {
  for (const m of Object.values(api)) m.mockReset()
})

const mountIt = async () => {
  const w = mount(VisitRecordView, { global: { stubs } })
  await flushPromises()
  return w
}

describe('VisitRecordView', () => {
  it('shows what the visit agreed to, word for word, with each version and answer', async () => {
    api.get.mockResolvedValue({ success: true, data: record() })
    const w = await mountIt()
    expect(api.get).toHaveBeenCalledWith('v1')
    const waiver = w.get('[data-test="agreement-waiver"]')
    expect(waiver.text()).toContain('version 2')
    expect(waiver.text()).toContain('Agreed.')
    expect(waiver.html()).toContain('<p>At your own risk.</p>')
    expect(w.get('[data-test="agreement-photos"]').text()).toContain('Answered no.')
    expect(w.find('[data-test="unverified"]').exists()).toBe(false)
  })

  it('loads the signature and photo only when asked for', async () => {
    api.get.mockResolvedValue({ success: true, data: record() })
    const w = await mountIt()
    expect(w.find('img').exists()).toBe(false)
    await w.get('[data-test="show-signature"]').trigger('click')
    const img = w.get('[data-test="media-signature"] img')
    expect(img.attributes('src')).toBe('/api/admin/visitors/visits/v1/media/signature')
    expect(w.find('[data-test="media-photo"] img').exists()).toBe(false)
  })

  it('warns when a digest no longer checks out', async () => {
    api.get.mockResolvedValue({
      success: true,
      data: record({ agreements: [agreement({ verified: false })] }),
    })
    const w = await mountIt()
    expect(w.get('[data-test="unverified"]').text()).toContain('Do not rely on this record')
  })

  it('says who signed for a minor, and why there is no photo', async () => {
    api.get.mockResolvedValue({
      success: true,
      data: record({
        minor: true,
        guardian_name: 'Grace',
        photo_status: 'denied',
        media: ['signature'],
      }),
    })
    const w = await mountIt()
    expect(w.get('[data-test="minor"]').text()).toContain('Grace')
    expect(w.get('[data-test="no-photo"]').text()).toContain('camera was refused')
    expect(w.find('[data-test="media-photo"]').exists()).toBe(false)
  })

  it('holds a visit with its reason, and releases it', async () => {
    api.get.mockResolvedValue({ success: true, data: record() })
    api.hold.mockResolvedValue({
      success: true,
      data: { id: 'v1', held_at: '2026-12-05T00:00:00Z', hold_reason: 'the broken window' },
    })
    api.release.mockResolvedValue({ success: true, data: { id: 'v1', held_at: null } })
    const w = await mountIt()
    await w.get('#hold-reason').setValue('  the broken window ')
    await w.get('[data-test="hold"] form').trigger('submit')
    await flushPromises()
    expect(api.hold).toHaveBeenCalledWith('v1', 'the broken window')
    expect(w.get('[data-test="held"]').text()).toContain('the broken window')
    await w.get('[data-test="release"]').trigger('click')
    await flushPromises()
    expect(api.release).toHaveBeenCalledWith('v1')
    expect(w.find('[data-test="held"]').exists()).toBe(false)
  })

  it('says when retention removed its media', async () => {
    api.get.mockResolvedValue({
      success: true,
      data: record({ media: [], media_removed_at: '2026-12-05T03:00:00Z' }),
    })
    const w = await mountIt()
    expect(w.get('[data-test="media-removed"]').text()).toContain('Retention removed')
  })
})
