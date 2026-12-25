// The wiki's and site's dashboard cards refresh their pages from Git (#306).
//
// These buttons lived in AdminView, untested, and reported into the
// dashboard's shared message box. They are now one component the two modules
// share, and the outcome shows in the card. This holds what the old handlers
// did: the POST, the server's message or the card's own on success and on
// refusal, a network failure, the button held while it runs, and the outcome
// clearing after five seconds.
//
// What this does not prove: that the server refreshes anything. That is
// e2e/drivers/pages.mjs against the stack.

import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'

import PagesRefreshCard from '@/components/PagesRefreshCard.vue'

// The card is given the request to send; the real ones are pagesAdminApi's,
// whose paths and options the dashboard spec and the first case here hold.
import { pagesAdminApi } from '@/utils/api'

const props = {
  refresh: pagesAdminApi.refreshWiki,
  title: 'Wiki Pages',
  blurb: 'Refresh wiki pages from the Git repository.',
  button: 'Refresh Wiki',
  icon: 'M0 0',
  done: 'Wiki pages refreshed successfully',
  failed: 'Failed to refresh wiki pages',
}

const fetchMock = vi.fn()

function answer(ok: boolean, body: Record<string, unknown>) {
  fetchMock.mockResolvedValue({ ok, json: () => Promise.resolve(body) })
}

beforeEach(() => {
  fetchMock.mockReset()
  vi.stubGlobal('fetch', fetchMock)
})

afterEach(() => {
  vi.unstubAllGlobals()
  vi.useRealTimers()
})

async function press() {
  const w = mount(PagesRefreshCard, { props })
  await w.find('button').trigger('click')
  await flushPromises()
  return w
}

describe('PagesRefreshCard', () => {
  it('posts to its endpoint with the session cookie', async () => {
    answer(true, { success: true })
    await press()
    expect(fetchMock).toHaveBeenCalledTimes(1)
    const [url, init] = fetchMock.mock.calls[0] as [string, RequestInit]
    expect(url).toBe('/api/admin/pages/wiki/refresh')
    expect(init.method).toBe('POST')
    expect(init.credentials).toBe('include')
  })

  it("says the server's message on success, or its own", async () => {
    answer(true, { success: true, message: 'Refreshed 12 pages' })
    let w = await press()
    expect(w.find('[role="status"]').text()).toBe('Refreshed 12 pages')
    expect(w.find('[role="status"]').classes()).toContain('alert-success')

    answer(true, { success: true })
    w = await press()
    expect(w.find('[role="status"]').text()).toBe('Wiki pages refreshed successfully')
  })

  it("says the server's refusal, or its own, as an error", async () => {
    answer(false, { success: false, error: 'Wiki is disabled' })
    let w = await press()
    expect(w.find('[role="status"]').text()).toBe('Wiki is disabled')
    expect(w.find('[role="status"]').classes()).toContain('alert-error')

    // A 200 that does not say success is a failure too.
    answer(true, { success: false })
    w = await press()
    expect(w.find('[role="status"]').text()).toBe('Failed to refresh wiki pages')
    expect(w.find('[role="status"]').classes()).toContain('alert-error')
  })

  it('says a network failure', async () => {
    fetchMock.mockRejectedValue(new Error('Failed to fetch'))
    const w = await press()
    expect(w.find('[role="status"]').text()).toBe('Failed to fetch')
    expect(w.find('[role="status"]').classes()).toContain('alert-error')
  })

  it('holds the button while the refresh runs', async () => {
    let finish: (v: unknown) => void = () => {}
    fetchMock.mockReturnValue(new Promise((r) => (finish = r)))
    const w = mount(PagesRefreshCard, { props })
    await w.find('button').trigger('click')
    expect(w.find('button').attributes('disabled')).toBeDefined()
    expect(w.find('button .loading-spinner').exists()).toBe(true)
    finish({ ok: true, json: () => Promise.resolve({ success: true }) })
    await flushPromises()
    expect(w.find('button').attributes('disabled')).toBeUndefined()
    expect(w.find('button').text()).toBe('Refresh Wiki')
  })

  it('clears the outcome after five seconds, not before', async () => {
    vi.useFakeTimers()
    answer(true, { success: true })
    const w = await press()
    await vi.advanceTimersByTimeAsync(4900)
    expect(w.find('[role="status"]').exists()).toBe(true)
    await vi.advanceTimersByTimeAsync(200)
    expect(w.find('[role="status"]').exists()).toBe(false)
  })
})
