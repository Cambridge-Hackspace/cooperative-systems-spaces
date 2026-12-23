// Tier 2: SigningStepDocumentsModal (#296).
//
// Which documents a signing step asks for. Under test: only documents for
// members (or both) and not retired are offered; the step's current documents
// start chosen, in order; adding, reordering and removing change what is sent;
// a refusal is shown and nothing is emitted.

import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'

const docsApi = vi.hoisted(() => ({ list: vi.fn() }))
const signApi = vi.hoisted(() => ({ step: vi.fn(), setDocuments: vi.fn() }))
vi.mock('@/utils/api', () => ({ visitorDocumentsApi: docsApi, memberDocumentsApi: signApi }))

import SigningStepDocumentsModal from '@/components/SigningStepDocumentsModal.vue'

const ok = <T>(data: T) => Promise.resolve({ success: true, data })

const pooled = (id: string, title: string, audience: string, retired_at: string | null = null) => ({
  id,
  slug: id,
  audience,
  retired_at,
  current: { title },
})

import type { TrainingStep } from '@/types'

const step = {
  id: 'step-1',
  step_name: 'Sign the membership documents',
  kind: 'signature',
} as unknown as TrainingStep

beforeEach(() => {
  vi.clearAllMocks()
  docsApi.list.mockReturnValue(
    ok([
      pooled('waiver', 'Liability waiver', 'both'),
      pooled('rules', 'House rules', 'members'),
      pooled('guest', 'Guest expectations', 'visitors'),
      pooled('old', 'Old waiver', 'members', '2026-01-01T00:00:00Z'),
    ])
  )
  signApi.step.mockReturnValue(ok({ documents: [{ document_id: 'waiver' }] }))
  signApi.setDocuments.mockReturnValue(ok({}))
})

async function mounted() {
  const w = mount(SigningStepDocumentsModal, { props: { step } })
  await flushPromises()
  return w
}

describe('SigningStepDocumentsModal', () => {
  it('offers only live documents written for members', async () => {
    const w = await mounted()
    expect(w.findAll('.chosen-doc').map((r) => r.text())).toEqual([
      expect.stringContaining('Liability waiver'),
    ])
    expect(w.findAll('button.add-doc').map((b) => b.text())).toEqual(['House rules'])
  })

  it('sends the chosen documents in the order arranged', async () => {
    const w = await mounted()
    await w.find('button.add-doc').trigger('click')
    await w.findAll('button.move-up')[1]?.trigger('click')
    await w.find('button.save-docs').trigger('click')
    await flushPromises()
    expect(signApi.setDocuments).toHaveBeenCalledWith('step-1', ['rules', 'waiver'])
    expect(w.emitted('saved')).toHaveLength(1)
  })

  it('removes a document', async () => {
    const w = await mounted()
    await w.find('button.remove-doc').trigger('click')
    await w.find('button.save-docs').trigger('click')
    await flushPromises()
    expect(signApi.setDocuments).toHaveBeenCalledWith('step-1', [])
  })

  it('shows a refusal and stays open', async () => {
    signApi.setDocuments.mockReturnValue(
      Promise.resolve({ success: false, error: 'guest is for visitors only' })
    )
    const w = await mounted()
    await w.find('button.save-docs').trigger('click')
    await flushPromises()
    expect(w.find('[role="alert"]').text()).toContain('visitors only')
    expect(w.emitted('saved')).toBeUndefined()
  })
})
