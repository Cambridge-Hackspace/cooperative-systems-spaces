// Tier 2: writing the documents visitors agree to at the visitor kiosk (#256).
//
// What a reader could get wrong by assuming: that changing a document edits
// it (it publishes a new version, and the old one stays), and that "agree
// again after" left blank is zero days (it is "only when the wording
// changes", sent as null).

import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'

const api = vi.hoisted(() => ({
  list: vi.fn(),
  create: vi.fn(),
  update: vi.fn(),
  versions: vi.fn(),
  publish: vi.fn(),
  preview: vi.fn(),
}))
vi.mock('@/utils/api', () => ({ visitorDocumentsApi: api }))

import VisitorDocumentsManagement from '@/components/VisitorDocumentsManagement.vue'

const stubs = {
  'router-link': { props: ['to'], template: '<a :href="to"><slot /></a>' },
  // Its own spec: VisitorKiosksManagement.spec.ts.
  VisitorKiosksManagement: true,
}
const version = (over: Record<string, unknown> = {}) => ({
  id: 'v1',
  version: 1,
  title: 'Liability waiver',
  kind: 'required',
  body_markdown: 'You use the space at your own risk.',
  html: '<p>You use the space at your own risk.</p>\n',
  sha256: 'a'.repeat(64),
  created_by: null,
  created_at: '2026-12-04T12:00:00Z',
  ...over,
})
const doc = (over: Record<string, unknown> = {}) => ({
  id: 'd1',
  slug: 'waiver',
  position: 10,
  agreement_days: 365,
  retired_at: null,
  created_at: '2026-12-04T12:00:00Z',
  updated_at: '2026-12-04T12:00:00Z',
  audience: 'visitors',
  members_sign_again: true,
  current: version(),
  ...over,
})

beforeEach(() => {
  for (const m of Object.values(api)) m.mockReset()
  api.list.mockResolvedValue({ success: true, data: [doc()] })
})

const mountIt = async () => {
  const w = mount(VisitorDocumentsManagement, { global: { stubs } })
  await flushPromises()
  return w
}

describe('VisitorDocumentsManagement', () => {
  it('lists each document with its current version and agreement period', async () => {
    const w = await mountIt()
    const card = w.get('[data-test="doc-waiver"]')
    expect(card.text()).toContain('Liability waiver')
    expect(card.text()).toContain('Version 1')
    expect(card.text()).toContain('after 365 days')
  })

  it('says the kiosk has nothing to show without documents', async () => {
    api.list.mockResolvedValue({ success: true, data: [] })
    const w = await mountIt()
    expect(w.get('[data-test="empty"]').text()).toContain('nothing to show')
  })

  it('adds a document, sending a blank period as null rather than zero', async () => {
    api.list.mockResolvedValue({ success: true, data: [] })
    api.create.mockResolvedValue({ success: true, data: doc({ slug: 'rules', id: 'd2' }) })
    const w = await mountIt()
    await w.get('#doc-slug').setValue(' rules ')
    await w.get('#doc-title').setValue('Guest expectations')
    await w.get('#doc-kind').setValue('choice')
    await w.get('#doc-body').setValue('Be kind.')
    await w.get('[data-test="editor"]').trigger('submit')
    await flushPromises()
    expect(api.create).toHaveBeenCalledWith({
      slug: 'rules',
      title: 'Guest expectations',
      kind: 'choice',
      body: 'Be kind.',
      position: 0,
      agreement_days: null,
      audience: 'visitors',
      members_sign_again: true,
    })
    expect(w.find('[data-test="doc-rules"]').exists()).toBe(true)
  })

  it('changes who reads a document, and whether members sign again', async () => {
    // #296: the pool serves members too.
    api.update.mockResolvedValue({
      success: true,
      data: doc({ audience: 'members', members_sign_again: true }),
    })
    const w = await mountIt()
    expect(w.find('[data-test="sign-again-waiver"]').exists()).toBe(false)
    await w.get('[data-test="audience-waiver"]').setValue('members')
    await flushPromises()
    expect(api.update).toHaveBeenCalledWith('d1', { audience: 'members' })
    await w.get('[data-test="sign-again-waiver"]').setValue(false)
    await flushPromises()
    expect(api.update).toHaveBeenLastCalledWith('d1', { members_sign_again: false })
  })

  it('sends a typed period as a number of days', async () => {
    api.list.mockResolvedValue({ success: true, data: [] })
    api.create.mockResolvedValue({ success: true, data: doc() })
    const w = await mountIt()
    await w.get('#doc-slug').setValue('waiver')
    await w.get('#doc-title').setValue('Waiver')
    await w.get('#doc-body').setValue('Text.')
    await w.get('#doc-days').setValue('30')
    await w.get('[data-test="editor"]').trigger('submit')
    await flushPromises()
    expect(api.create.mock.calls[0]?.[0]).toMatchObject({ agreement_days: 30 })
  })

  it('publishes new wording as a new version, starting from the current text', async () => {
    api.publish.mockResolvedValue({ success: true, data: version({ id: 'v2', version: 2 }) })
    const w = await mountIt()
    await w.get('[data-test="edit-waiver"]').trigger('click')
    expect((w.get('#doc-body').element as HTMLTextAreaElement).value).toBe(
      'You use the space at your own risk.'
    )
    expect(w.find('#doc-slug').exists()).toBe(false)
    await w.get('#doc-body').setValue('New wording.')
    await w.get('[data-test="editor"]').trigger('submit')
    await flushPromises()
    expect(api.publish).toHaveBeenCalledWith('d1', {
      title: 'Liability waiver',
      kind: 'required',
      body: 'New wording.',
    })
    expect(api.create).not.toHaveBeenCalled()
    expect(w.get('[data-test="notice"]').text()).toContain('version 2')
    expect(api.list).toHaveBeenCalledTimes(2)
  })

  it('shows the preview the server renders', async () => {
    api.preview.mockResolvedValue({ success: true, data: { html: '<h1>Rules</h1>' } })
    const w = await mountIt()
    await w.get('#doc-body').setValue('# Rules')
    await w.get('[data-test="preview-button"]').trigger('click')
    await flushPromises()
    expect(api.preview).toHaveBeenCalledWith('# Rules')
    expect(w.get('[data-test="preview"] h1').text()).toBe('Rules')
  })

  it('lists the versions on request', async () => {
    api.versions.mockResolvedValue({
      success: true,
      data: [version({ id: 'v2', version: 2, sha256: 'b'.repeat(64) }), version()],
    })
    const w = await mountIt()
    await w.get('[data-test="history-waiver"]').trigger('click')
    await flushPromises()
    const items = w.get('[data-test="versions-waiver"]').findAll('li')
    expect(items.map((i) => i.text().slice(0, 9))).toEqual(['Version 2', 'Version 1'])
  })

  it('retires a document', async () => {
    api.update.mockResolvedValue({
      success: true,
      data: doc({ retired_at: '2026-12-05T00:00:00Z' }),
    })
    const w = await mountIt()
    await w.get('[data-test="retire-waiver"]').trigger('click')
    await flushPromises()
    expect(api.update).toHaveBeenCalledWith('d1', { retired: true })
    expect(w.get('[data-test="doc-waiver"]').text()).toContain('retired')
  })

  it('shows a retired document again', async () => {
    api.list.mockResolvedValue({
      success: true,
      data: [doc({ retired_at: '2026-12-05T00:00:00Z' })],
    })
    api.update.mockResolvedValue({ success: true, data: doc() })
    const w = await mountIt()
    const button = w.get('[data-test="retire-waiver"]')
    expect(button.text()).toBe('Show it again')
    await button.trigger('click')
    await flushPromises()
    expect(api.update).toHaveBeenCalledWith('d1', { retired: false })
    expect(w.get('[data-test="doc-waiver"]').text()).not.toContain('retired')
  })

  it('shows the server refusing a change', async () => {
    api.publish.mockResolvedValue({
      success: false,
      error: 'That is the wording already published, as version 1',
    })
    const w = await mountIt()
    await w.get('[data-test="edit-waiver"]').trigger('click')
    await w.get('[data-test="editor"]').trigger('submit')
    await flushPromises()
    expect(w.get('[data-test="error"]').text()).toContain('already published')
  })
})
