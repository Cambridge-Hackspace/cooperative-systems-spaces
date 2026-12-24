// Tier 2: SignDocumentsView (#296).
//
// A member signs a step's documents on the page. Under test: the first unsigned
// document is the one offered; Sign stays off until they have ticked the
// agreement and typed a name (or drawn); what is sent names the exact version
// and digest shown, the method, and the name or the drawing; a step allowing
// one method offers only that one; a refusal is shown in the server's words and
// a "changed" refusal reloads the step; a complete step says so.
//
// What this does NOT prove: that the server checks any of it. The unit tests of
// member_signing and the stack's signing driver carry that.

import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'

const api = vi.hoisted(() => ({ step: vi.fn(), sign: vi.fn() }))
vi.mock('@/utils/api', () => ({ memberDocumentsApi: api }))
vi.mock('vue-router', () => ({ useRoute: () => ({ params: { stepId: 'step-1' } }) }))

import SignDocumentsView from '@/views/SignDocumentsView.vue'

const ok = <T>(data: T) => Promise.resolve({ success: true, data })
const fail = (error: string) => Promise.resolve({ success: false, error })

function doc(n: number, signed = false) {
  return {
    document_id: `d-${n}`,
    version_id: `v-${n}`,
    version: n + 1,
    title: n === 1 ? 'Liability waiver' : 'House rules',
    html: `<p>Text ${n}</p>`,
    sha256: `${n}`.repeat(64),
    signed: signed
      ? {
          id: `sig-${n}`,
          document_id: `d-${n}`,
          version_id: `v-${n}`,
          version: n + 1,
          title: 'x',
          sha256: 'x',
          method: 'typed',
          typed_name: 'Ada Okafor',
          signed_at: '2026-12-20T10:00:00Z',
        }
      : null,
  }
}

function step(over: Record<string, unknown> = {}) {
  return {
    step_id: 'step-1',
    step_name: 'Sign the membership documents',
    signature_methods: 'either',
    documents: [doc(1), doc(2)],
    complete: false,
    ...over,
  }
}

const stubs = { RouterLink: { props: ['to'], template: '<a :href="to"><slot /></a>' } }

async function mounted() {
  const w = mount(SignDocumentsView, { global: { stubs } })
  await flushPromises()
  return w
}

beforeEach(() => {
  vi.clearAllMocks()
  api.step.mockReturnValue(ok(step()))
})

describe('SignDocumentsView', () => {
  it('offers the first document not yet signed', async () => {
    api.step.mockReturnValue(ok(step({ documents: [doc(1, true), doc(2)] })))
    const w = await mounted()
    expect(w.find('h2').text()).toBe('House rules')
    expect(w.find('[aria-label="Document text"]').html()).toContain('Text 2')
  })

  it('will not sign until they agree and type a name', async () => {
    const w = await mounted()
    const sign = () => w.find('button.sign').attributes('disabled')
    expect(sign()).toBeDefined()
    await w.find('input.typed-name').setValue('Ada Okafor')
    expect(sign()).toBeDefined()
    await w.find('input.agree').setValue(true)
    expect(sign()).toBeUndefined()
    await w.find('input.typed-name').setValue('A')
    expect(sign()).toBeDefined()
  })

  it('sends the exact version and digest shown, with the typed name', async () => {
    api.sign.mockReturnValue(ok(step({ documents: [doc(1, true), doc(2)] })))
    const w = await mounted()
    await w.find('input.typed-name').setValue('  Ada Okafor ')
    await w.find('input.agree').setValue(true)
    await w.find('form').trigger('submit')
    await flushPromises()
    expect(api.sign).toHaveBeenCalledWith('step-1', {
      version_id: 'v-1',
      sha256: '1'.repeat(64),
      method: 'typed',
      typed_name: 'Ada Okafor',
    })
    // The next document is offered, and unticked.
    expect(w.find('h2').text()).toBe('House rules')
    expect((w.find('input.agree').element as HTMLInputElement).checked).toBe(false)
  })

  it('sends a drawing as a PNG once something is drawn', async () => {
    api.sign.mockReturnValue(ok(step()))
    const w = await mounted()
    await w.find('button.method-drawn').trigger('click')
    const canvas = w.find('canvas.signature-pad')
    ;(canvas.element as HTMLCanvasElement).toDataURL = () => 'data:image/png;base64,AAAA'
    await w.find('input.agree').setValue(true)
    expect(w.find('button.sign').attributes('disabled')).toBeDefined()
    await canvas.trigger('pointerdown')
    await canvas.trigger('pointermove')
    await canvas.trigger('pointerup')
    expect(w.find('button.sign').attributes('disabled')).toBeUndefined()
    await w.find('form').trigger('submit')
    await flushPromises()
    expect(api.sign).toHaveBeenCalledWith('step-1', {
      version_id: 'v-1',
      sha256: '1'.repeat(64),
      method: 'drawn',
      drawing: 'data:image/png;base64,AAAA',
    })
  })

  it('offers only the method a step allows', async () => {
    api.step.mockReturnValue(ok(step({ signature_methods: 'drawn' })))
    const w = await mounted()
    expect(w.find('button.method-typed').exists()).toBe(false)
    expect(w.find('canvas.signature-pad').exists()).toBe(true)
    expect(w.find('input.typed-name').exists()).toBe(false)
  })

  it('shows a refusal in the server’s words and reloads a changed document', async () => {
    api.sign.mockReturnValue(fail('That document has changed since the page loaded; read it again'))
    const w = await mounted()
    await w.find('input.typed-name').setValue('Ada Okafor')
    await w.find('input.agree').setValue(true)
    await w.find('form').trigger('submit')
    await flushPromises()
    expect(w.find('[role="alert"]').text()).toContain('has changed')
    expect(api.step).toHaveBeenCalledTimes(2)
  })

  it('does not reload for a refusal that is not about a change', async () => {
    api.sign.mockReturnValue(fail('Type your full name to sign'))
    const w = await mounted()
    await w.find('input.typed-name').setValue('Ada Okafor')
    await w.find('input.agree').setValue(true)
    await w.find('form').trigger('submit')
    await flushPromises()
    expect(w.find('[role="alert"]').text()).toContain('full name')
    expect(api.step).toHaveBeenCalledTimes(1)
  })

  it('says so when every document is signed', async () => {
    api.step.mockReturnValue(ok(step({ documents: [doc(1, true), doc(2, true)], complete: true })))
    const w = await mounted()
    expect(w.find('[data-testid="sign-complete"]').exists()).toBe(true)
    expect(w.find('form').exists()).toBe(false)
    expect(w.findAll('a.signed-copy-link').map((a) => a.attributes('href'))).toEqual([
      '/signatures/sig-1',
      '/signatures/sig-2',
    ])
  })

  it('says a step with no documents cannot be signed yet', async () => {
    api.step.mockReturnValue(ok(step({ documents: [] })))
    const w = await mounted()
    expect(w.find('[data-testid="sign-empty"]').exists()).toBe(true)
  })
})
