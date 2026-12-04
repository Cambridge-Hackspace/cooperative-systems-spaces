// Tier 2: the list of visits (#256, part 6).
//
// What a reader could get wrong by assuming: that it loads every visit at
// once (it pages, newest first, asking for those before the last one shown).

import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'

const api = vi.hoisted(() => ({ list: vi.fn(), get: vi.fn() }))
vi.mock('@/utils/api', () => ({ visitsApi: api }))

import VisitsView from '@/views/VisitsView.vue'

const stubs = { 'router-link': { props: ['to'], template: '<a :href="to"><slot /></a>' } }
const visit = (i: number, over: Record<string, unknown> = {}) => ({
  id: `v${i}`,
  created_at: `2026-12-0${(i % 9) + 1}T10:00:00Z`,
  kiosk_id: 'k1',
  kiosk: 'Front door',
  visitor_name: `Visitor ${i}`,
  email: null,
  phone: null,
  minor: false,
  guardian_name: null,
  photo_status: null,
  ...over,
})

beforeEach(() => {
  api.list.mockReset()
})

describe('VisitsView', () => {
  it('lists the visits, saying who signed for a minor and how the photo went', async () => {
    api.list.mockResolvedValue({
      success: true,
      data: [visit(1, { minor: true, guardian_name: 'Grace', photo_status: 'denied' })],
    })
    const w = mount(VisitsView, { global: { stubs } })
    await flushPromises()
    const row = w.get('[data-test="visit-v1"]')
    expect(row.text()).toContain('Visitor 1')
    expect(row.text()).toContain('signed by Grace')
    expect(row.text()).toContain('camera refused')
    expect(row.get('a').attributes('href')).toBe('/admin/visitors/visits/v1')
    expect(w.find('[data-test="more"]').exists()).toBe(false)
  })

  it('pages back from the last one shown', async () => {
    const page = Array.from({ length: 50 }, (_, i) => visit(i))
    api.list.mockResolvedValueOnce({ success: true, data: page })
    api.list.mockResolvedValueOnce({ success: true, data: [visit(99)] })
    const w = mount(VisitsView, { global: { stubs } })
    await flushPromises()
    await w.get('[data-test="more"]').trigger('click')
    await flushPromises()
    expect(api.list).toHaveBeenLastCalledWith(page[49].created_at)
    expect(w.findAll('tbody tr')).toHaveLength(51)
    expect(w.find('[data-test="more"]').exists()).toBe(false)
  })

  it('says so when there are none, and when it cannot load them', async () => {
    api.list.mockResolvedValue({ success: true, data: [] })
    const w = mount(VisitsView, { global: { stubs } })
    await flushPromises()
    expect(w.find('[data-test="empty"]').exists()).toBe(true)
    api.list.mockResolvedValue({ success: false, error: 'Seeing the visits needs visitors.read' })
    const v = mount(VisitsView, { global: { stubs } })
    await flushPromises()
    expect(v.get('[data-test="error"]').text()).toContain('visitors.read')
  })
})
