// Tier 2: signing up from the visitor kiosk's link (#256, part 4b).
//
// What a reader could get wrong by assuming: that the claim fills in the
// account (it pre-fills what the visitor typed at the kiosk, and is sent with
// the registration so the server makes the visit theirs), or that a claim
// that is used or out of date blocks signing up (it is just left off).

import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { setActivePinia, createPinia } from 'pinia'

/** The page's own address: the claim is read from it. */
function at(search: string) {
  window.history.replaceState(null, '', `/register${search}`)
}

import RegisterView from '@/views/RegisterView.vue'
import { useAuthStore } from '@/stores/auth'

const fetchMock = vi.fn()
const ok = (data: unknown) => Promise.resolve({ ok: true, json: () => Promise.resolve({ data }) })

beforeEach(() => {
  setActivePinia(createPinia())
  vi.stubGlobal('fetch', fetchMock)
  fetchMock.mockReset()
})
afterEach(() => {
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
})

const mountIt = async () => {
  const w = mount(RegisterView, {
    global: { stubs: { RouterLink: { template: '<a><slot /></a>' } } },
  })
  await flushPromises()
  return w
}

describe('signing up from the visitor kiosk', () => {
  it('fills in what the visitor gave, and sends the claim with the sign-up', async () => {
    at('?claim=CLAIM123')
    fetchMock.mockImplementation((url: string) =>
      url.startsWith('/api/public/visitor-claims/')
        ? ok({ name: 'Ada Lovelace', email: 'ada@example.org' })
        : ok({ registration_challenge: { enabled: false, terms_of_service_checkbox: false } })
    )
    const store = useAuthStore()
    const register = vi.spyOn(store, 'register').mockResolvedValue(true)
    const w = await mountIt()
    expect(fetchMock).toHaveBeenCalledWith('/api/public/visitor-claims/CLAIM123')
    expect(w.find('[data-test="from-kiosk"]').exists()).toBe(true)
    const values = w.findAll('input').map((i) => (i.element as HTMLInputElement).value)
    expect(values).toContain('Ada Lovelace')
    expect(values).toContain('ada@example.org')
    await w.get('form').trigger('submit')
    await flushPromises()
    expect(register.mock.calls[0]?.[0]).toMatchObject({
      visit_claim: 'CLAIM123',
      full_name: 'Ada Lovelace',
    })
  })

  it('signs up without a claim that is used or out of date', async () => {
    at('?claim=STALE')
    fetchMock.mockImplementation((url: string) =>
      url.startsWith('/api/public/visitor-claims/')
        ? Promise.resolve({ ok: false, json: () => Promise.resolve({}) })
        : ok({ registration_challenge: { enabled: false, terms_of_service_checkbox: false } })
    )
    const store = useAuthStore()
    const register = vi.spyOn(store, 'register').mockResolvedValue(true)
    const w = await mountIt()
    expect(w.find('[data-test="from-kiosk"]').exists()).toBe(false)
    await w.get('form').trigger('submit')
    await flushPromises()
    expect(register.mock.calls[0]?.[0]).not.toHaveProperty('visit_claim')
  })

  it('asks for no claim without the link', async () => {
    at('')
    fetchMock.mockImplementation(() => ok({ registration_challenge: { enabled: false } }))
    await mountIt()
    expect(fetchMock.mock.calls.some(([u]) => String(u).includes('visitor-claims'))).toBe(false)
  })
})
