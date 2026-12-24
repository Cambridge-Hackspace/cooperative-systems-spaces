// #304: the space's own pages come from its site-pages repository.
//
// BrandPage has three outcomes, and the one that matters most is the one a
// lazy implementation gets wrong: a page that *failed to load* must not be
// shown as a page that *does not exist*. A server that is down would otherwise
// turn a space's privacy policy into "hasn't published its privacy policy yet",
// which is a false statement about the space, made with confidence.
//
// BrandContact is the fallbacks' "how to reach us", from [branding]. It must
// render nothing when nothing is configured, never an empty heading.

import { afterEach, describe, expect, it, vi } from 'vitest'
import { createTestingPinia } from '@pinia/testing'
import { flushPromises, mount } from '@vue/test-utils'
import BrandContact from '@/components/BrandContact.vue'
import BrandPage from '@/components/BrandPage.vue'
import { useConfigStore } from '@/stores/config'

function respond(status: number, body?: unknown) {
  return vi.fn().mockResolvedValue({
    ok: status >= 200 && status < 300,
    status,
    json: () => Promise.resolve(body),
  })
}

function mountPage(slug = 'about') {
  return mount(BrandPage, {
    props: { slug },
    slots: { fallback: '<p class="fb">neutral fallback</p>' },
  })
}

afterEach(() => {
  vi.unstubAllGlobals()
})

describe('BrandPage', () => {
  it("shows the space's page when the repository has it, and asks for it by slug", async () => {
    const fetchMock = respond(200, {
      title: 'About',
      slug: 'about',
      html_content: '<h1>About us</h1><p>We make things.</p>',
    })
    vi.stubGlobal('fetch', fetchMock)
    const w = mountPage('about')
    await flushPromises()
    expect(fetchMock).toHaveBeenCalledWith('/api/pages/page/about')
    expect(w.html()).toContain('We make things.')
    expect(w.find('.fb').exists()).toBe(false)
  })

  it('shows the neutral fallback only when the page does not exist (404)', async () => {
    vi.stubGlobal('fetch', respond(404, { success: false }))
    const w = mountPage()
    await flushPromises()
    expect(w.find('.fb').exists()).toBe(true)
    expect(w.find('[role="alert"]').exists()).toBe(false)
  })

  it('a server error is an error, not "not published"', async () => {
    vi.stubGlobal('fetch', respond(500, { success: false }))
    const w = mountPage()
    await flushPromises()
    expect(w.find('[role="alert"]').text()).toContain('500')
    expect(w.find('.fb').exists()).toBe(false)
  })

  it('a dropped connection is an error, not "not published"', async () => {
    vi.stubGlobal('fetch', vi.fn().mockRejectedValue(new TypeError('Failed to fetch')))
    const w = mountPage()
    await flushPromises()
    expect(w.find('[role="alert"]').exists()).toBe(true)
    expect(w.find('.fb').exists()).toBe(false)
  })

  it('a slug is sent as one path segment', async () => {
    const fetchMock = respond(404)
    vi.stubGlobal('fetch', fetchMock)
    mountPage('../admin')
    await flushPromises()
    expect(fetchMock).toHaveBeenCalledWith('/api/pages/page/..%2Fadmin')
  })
})

describe('BrandContact', () => {
  function mountContact(branding?: {
    contact_email: string
    links: { label: string; url: string }[]
  }) {
    const pinia = createTestingPinia({ createSpy: vi.fn, stubActions: false })
    const store = useConfigStore(pinia)
    store.config = branding ? ({ branding } as never) : null
    return mount(BrandContact, { global: { plugins: [pinia] } })
  }

  it('renders nothing at all when the space configured nothing', () => {
    expect(mountContact().html()).not.toContain('Get in touch')
    expect(mountContact({ contact_email: '  ', links: [] }).html()).not.toContain('Get in touch')
  })

  it("shows the space's address and its links, in order", () => {
    const w = mountContact({
      contact_email: 'hello@example.org',
      links: [
        { label: 'Events', url: 'https://example.org/events' },
        { label: 'Photos', url: 'https://photos.example.org/' },
      ],
    })
    expect(w.find('a[href="mailto:hello@example.org"]').exists()).toBe(true)
    expect(w.findAll('li a').map((a) => a.text())).toEqual(['Events', 'Photos'])
    expect(w.findAll('li a').map((a) => a.attributes('href'))).toEqual([
      'https://example.org/events',
      'https://photos.example.org/',
    ])
  })
})
