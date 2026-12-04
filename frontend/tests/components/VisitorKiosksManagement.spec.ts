// Tier 2: setting up visitor kiosks and pairing their displays (#256, part 2).
//
// What a reader could get wrong by assuming: that any device can be chosen as
// a display (only screens paired as kiosk displays, and not already one), and
// that it is bound like a tool's reader (it is bound in the `kiosk` role, and
// holds no lease, so a lost link is ignored).

import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'

const api = vi.hoisted(() => ({
  list: vi.fn(),
  create: vi.fn(),
  update: vi.fn(),
  devices: vi.fn(),
  bindings: vi.fn(),
  invite: vi.fn(),
  bindDisplay: vi.fn(),
  unbind: vi.fn(),
}))
vi.mock('@/utils/api', () => ({ visitorKiosksApi: api }))

import VisitorKiosksManagement from '@/components/VisitorKiosksManagement.vue'

const kiosk = {
  id: 'k1',
  name: 'Front door',
  place_id: null,
  take_photo: false,
  host_tap: 'off',
  created_at: '',
  updated_at: '',
}
const device = (id: string, roles: string[]) => ({
  id,
  name: `Screen ${id}`,
  roles,
  is_online: true,
})
const binding = (over: Record<string, unknown> = {}) => ({
  id: 'b1',
  resource_id: 'k1',
  device_id: 'd1',
  role: 'kiosk',
  name: 'Front door display',
  params: {},
  on_disconnect: 'ignore',
  created_at: '',
  updated_at: '',
  ...over,
})

beforeEach(() => {
  for (const m of Object.values(api)) m.mockReset()
  api.list.mockResolvedValue({ success: true, data: [kiosk] })
  api.devices.mockResolvedValue({
    success: true,
    data: [device('d1', ['kiosk']), device('d2', ['reader']), device('d3', ['kiosk'])],
  })
  api.bindings.mockResolvedValue({
    success: true,
    data: [binding({ id: 'other', resource_id: 'k9', device_id: 'd3' })],
  })
})

const mountIt = async () => {
  const w = mount(VisitorKiosksManagement)
  await flushPromises()
  return w
}

describe('VisitorKiosksManagement', () => {
  it('offers only free screens paired as kiosk displays', async () => {
    const w = await mountIt()
    const options = w
      .get('[data-test="choose-k1"]')
      .findAll('option')
      .map((o) => o.attributes('value'))
    expect(options).toEqual(['', 'd1'])
  })

  it('binds the chosen screen in the kiosk role, ignoring a lost link', async () => {
    api.bindDisplay.mockResolvedValue({ success: true, data: binding() })
    const w = await mountIt()
    await w.get('[data-test="choose-k1"]').setValue('d1')
    await w.get('[data-test="bind-k1"]').trigger('click')
    await flushPromises()
    expect(api.bindDisplay).toHaveBeenCalledWith('k1', 'd1', 'Front door display')
    expect(w.get('[data-test="display"]').text()).toContain('Screen d1')
  })

  it('makes a pairing code and says where to enter it', async () => {
    api.invite.mockResolvedValue({ success: true, data: { device_code: 'ABC123', expires_at: '' } })
    const w = await mountIt()
    await w.get('[data-test="pair-code"]').trigger('click')
    await flushPromises()
    expect(w.get('[data-test="code"]').text()).toContain('ABC123')
    expect(w.get('[data-test="code"]').text()).toContain('/visitor-kiosk')
  })

  it('adds a kiosk', async () => {
    api.list.mockResolvedValue({ success: true, data: [] })
    api.create.mockResolvedValue({ success: true, data: { ...kiosk, id: 'k2', name: 'Workshop' } })
    const w = await mountIt()
    expect(w.find('[data-test="no-kiosks"]').exists()).toBe(true)
    await w.get('#kiosk-name').setValue(' Workshop ')
    await w.get('[data-test="kiosk-create"]').trigger('submit')
    await flushPromises()
    expect(api.create).toHaveBeenCalledWith('Workshop')
    expect(w.find('[data-test="kiosk-k2"]').exists()).toBe(true)
  })

  it('turns the security photo on', async () => {
    api.update.mockResolvedValue({ success: true, data: { ...kiosk, take_photo: true } })
    const w = await mountIt()
    await w.get('[data-test="photo-k1"]').setValue(true)
    await flushPromises()
    expect(api.update).toHaveBeenCalledWith('k1', { take_photo: true })
    expect((w.get('[data-test="photo-k1"]').element as HTMLInputElement).checked).toBe(true)
  })

  it('turns the security photo off', async () => {
    api.list.mockResolvedValue({ success: true, data: [{ ...kiosk, take_photo: true }] })
    api.update.mockResolvedValue({ success: true, data: kiosk })
    const w = await mountIt()
    await w.get('[data-test="photo-k1"]').setValue(false)
    await flushPromises()
    expect(api.update).toHaveBeenCalledWith('k1', { take_photo: false })
  })

  it('shows the photo still off when the server refuses it', async () => {
    api.update.mockResolvedValue({
      success: false,
      error: 'add the visitor document named photo-notice first',
    })
    const w = await mountIt()
    await w.get('[data-test="photo-k1"]').setValue(true)
    await flushPromises()
    expect(w.get('[data-test="kiosk-error"]').text()).toContain('photo-notice')
    expect((w.get('[data-test="photo-k1"]').element as HTMLInputElement).checked).toBe(false)
  })

  it('sets whether the member visited taps their card', async () => {
    api.update.mockResolvedValue({ success: true, data: { ...kiosk, host_tap: 'required' } })
    const w = await mountIt()
    await w.get('[data-test="host-k1"]').setValue('required')
    await flushPromises()
    expect(api.update).toHaveBeenCalledWith('k1', { host_tap: 'required' })
  })

  it('shows the host setting unchanged when the server refuses it', async () => {
    api.update.mockResolvedValue({
      success: false,
      error: 'host_tap must be "off", "optional" or "required"',
    })
    const w = await mountIt()
    await w.get('[data-test="host-k1"]').setValue('optional')
    await flushPromises()
    expect((w.get('[data-test="host-k1"]').element as HTMLSelectElement).value).toBe('off')
    expect(w.get('[data-test="kiosk-error"]').text()).toContain('host_tap')
  })

  it('shows the server refusing', async () => {
    api.bindDisplay.mockResolvedValue({
      success: false,
      error: "device does not declare the 'kiosk' role",
    })
    const w = await mountIt()
    await w.get('[data-test="choose-k1"]').setValue('d1')
    await w.get('[data-test="bind-k1"]').trigger('click')
    await flushPromises()
    expect(w.get('[data-test="kiosk-error"]').text()).toContain("'kiosk' role")
  })
})
