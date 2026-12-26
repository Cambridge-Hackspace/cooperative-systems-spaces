// Tier 2: the visitor kiosk's own screen (#256, part 2).
//
// What a reader could get wrong by assuming:
// - that the kiosk signs in as a member (it pairs as a device, and sends only
//   its own device token);
// - that a visitor can agree without reading (each document must be scrolled
//   to its end first);
// - that a visit records answers loosely (each names the exact version and
//   digest it was shown);
// - that the last visitor's details linger (the screen resets after a visit,
//   and when left alone).

import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
const decode = vi.hoisted(() => vi.fn())
vi.mock('jsqr', () => ({ default: decode }))
vi.mock('qrcode', () => ({
  default: { toDataURL: vi.fn((text: string) => Promise.resolve(`data:qr,${text}`)) },
}))

import VisitorKioskView from '@/views/VisitorKioskView.vue'

type Reply = { status: number; body: unknown }
let replies: Record<string, Reply[]>
let sent: { method: string; url: string; headers: Record<string, string>; body: unknown }[]

/** The last visit sent: the screen also polls for a card, between times. */
const lastVisit = () => [...sent].reverse().find((r) => r.url === '/api/visitors/kiosk/visits')

function reply(key: string, status: number, body: unknown) {
  ;(replies[key] ??= []).push({ status, body })
}

const docs = [
  {
    slug: 'rules',
    version_id: 'v-rules',
    title: 'Guest expectations',
    kind: 'required',
    html: '<p>Be kind.</p>',
    sha256: 'a'.repeat(64),
  },
  {
    slug: 'photos',
    version_id: 'v-photos',
    title: 'Image consent',
    kind: 'choice',
    html: '<p>Photos?</p>',
    sha256: 'b'.repeat(64),
  },
  {
    slug: 'camera',
    version_id: 'v-camera',
    title: 'Security camera',
    kind: 'notice',
    html: '<p>Recorded.</p>',
    sha256: 'c'.repeat(64),
  },
]
const view = (over: Record<string, unknown> = {}) => ({
  kiosk: { id: 'k1', name: 'Front door' },
  documents: docs,
  ask_email: 'optional',
  ask_phone: 'off',
  minors: 'guardian',
  minor_question: 'Are you under 18?',
  minor_refusal: 'Come with a member.',
  take_photo: false,
  host_tap: 'off',
  ...over,
})

beforeEach(() => {
  localStorage.clear()
  replies = {}
  sent = []
  vi.stubGlobal(
    'fetch',
    vi.fn((url: string, init: RequestInit) => {
      const method = init.method ?? 'GET'
      sent.push({
        method,
        url,
        headers: (init.headers ?? {}) as Record<string, string>,
        body: init.body ? JSON.parse(init.body as string) : undefined,
      })
      const r = replies[`${method} ${url}`]?.shift() ?? {
        status: 500,
        body: { error: 'unexpected' },
      }
      return Promise.resolve({ status: r.status, json: () => Promise.resolve(r.body) } as Response)
    })
  )
  // jsdom has no canvas: a pen that draws nothing, and a PNG of four bytes.
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue({
    beginPath() {},
    drawImage() {},
    getImageData: () => ({ data: new Uint8ClampedArray(4) }),
    moveTo() {},
    lineTo() {},
    stroke() {},
    clearRect() {},
  } as unknown as CanvasRenderingContext2D)
  vi.spyOn(HTMLCanvasElement.prototype, 'toDataURL').mockImplementation((type?: string) =>
    type === 'image/jpeg' ? 'data:image/jpeg;base64,/9j/PHOTO' : 'data:image/png;base64,iVBORw0K'
  )
})

afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
})

const mountIt = async () => {
  const w = mount(VisitorKioskView, { attachTo: document.body })
  await flushPromises()
  return w
}

async function signIn(w: Awaited<ReturnType<typeof mountIt>>, name = 'Ada Lovelace') {
  await w.get('[data-test="start"]').trigger('click')
  await w.get('#visitor-name').setValue(name)
}

async function readAll(w: Awaited<ReturnType<typeof mountIt>>) {
  await w.get('[data-test="details"]').trigger('submit')
  await flushPromises()
  await w.get('[data-test="agree"]').trigger('click')
  await flushPromises()
  await w.get('[data-test="yes"]').trigger('click')
  await flushPromises()
  await w.get('[data-test="continue"]').trigger('click')
  await flushPromises()
}

async function draw(w: Awaited<ReturnType<typeof mountIt>>) {
  const pad = w.get('[data-test="pad"]')
  await pad.trigger('pointerdown')
  await pad.trigger('pointermove')
  await pad.trigger('pointerup')
}

describe('VisitorKioskView: pairing', () => {
  it('pairs as a kiosk device with a made-up address, and keeps only its token', async () => {
    reply('POST /api/devices/register', 201, { data: { device_id: 'd1', auth_token: 'TOKEN' } })
    reply('GET /api/visitors/kiosk', 200, { data: view() })
    const w = await mountIt()
    expect(w.find('[data-test="pair"]').exists()).toBe(true)
    expect(sent).toHaveLength(0)
    await w.get('#pair-code').setValue(' CODE123 ')
    await w.get('#pair-name').setValue('Front tablet')
    await w.get('[data-test="pair"]').trigger('submit')
    await flushPromises()
    const reg = sent[0]
    expect(reg.url).toBe('/api/devices/register')
    expect(reg.body).toMatchObject({
      device_code: 'CODE123',
      name: 'Front tablet',
      capabilities: { roles: ['kiosk'] },
      platform: 'other',
    })
    const mac = (reg.body as { mac_address: string }).mac_address
    expect(mac).toMatch(/^[0-9a-f]{2}(:[0-9a-f]{2}){5}$/)
    expect(parseInt(mac.slice(0, 2), 16) & 0b11).toBe(0b10)
    expect(localStorage.getItem('css-visitor-kiosk-token')).toBe('TOKEN')
    expect(sent[1].headers.Authorization).toBe('Bearer TOKEN')
    expect(w.find('[data-test="welcome"]').text()).toContain('Front door')
  })

  it('waits to be chosen as a display', async () => {
    localStorage.setItem('css-visitor-kiosk-token', 'TOKEN')
    reply('GET /api/visitors/kiosk', 403, { error: 'not a display' })
    const w = await mountIt()
    expect(w.find('[data-test="unbound"]').exists()).toBe(true)
  })

  it('pairs again when its token stops working', async () => {
    localStorage.setItem('css-visitor-kiosk-token', 'OLD')
    reply('GET /api/visitors/kiosk', 401, { error: 'no' })
    const w = await mountIt()
    expect(w.find('[data-test="pair"]').exists()).toBe(true)
    expect(localStorage.getItem('css-visitor-kiosk-token')).toBeNull()
    expect(w.get('[data-test="error"]').text()).toContain('no longer paired')
  })
})

describe('VisitorKioskView: a visit', () => {
  beforeEach(() => localStorage.setItem('css-visitor-kiosk-token', 'TOKEN'))

  it('records each answer with the version and digest it was shown, and the signature', async () => {
    reply('GET /api/visitors/kiosk', 200, { data: view() })
    reply('POST /api/visitors/kiosk/visits', 201, { data: { visit_id: 'v1' } })
    const w = await mountIt()
    await signIn(w)
    expect(w.find('#visitor-phone').exists()).toBe(false)
    await w.get('#visitor-email').setValue('ada@example.org')
    await readAll(w)
    expect(w.get('[data-test="submit"]').attributes('disabled')).toBeDefined()
    await draw(w)
    await w.get('[data-test="submit"]').trigger('click')
    await flushPromises()
    const visit = sent.find((s) => s.url === '/api/visitors/kiosk/visits')
    expect(visit.headers.Authorization).toBe('Bearer TOKEN')
    expect(visit.body).toMatchObject({
      name: 'Ada Lovelace',
      email: 'ada@example.org',
      phone: null,
      minor: false,
      guardian_name: null,
      signature: 'iVBORw0K',
      answers: [
        { version_id: 'v-rules', sha256: 'a'.repeat(64), answer: 'agreed' },
        { version_id: 'v-photos', sha256: 'b'.repeat(64), answer: 'yes' },
        { version_id: 'v-camera', sha256: 'c'.repeat(64), answer: 'shown' },
      ],
    })
    expect(w.get('[data-test="done"]').text()).toContain('Thanks, Ada.')
  })

  it('says the name label is printing, or to ask a member when it did not', async () => {
    reply('GET /api/visitors/kiosk', 200, { data: view() })
    reply('POST /api/visitors/kiosk/visits', 201, { data: { visit_id: 'v1', label: 'printed' } })
    const w = await mountIt()
    await signIn(w)
    await readAll(w)
    await draw(w)
    await w.get('[data-test="submit"]').trigger('click')
    await flushPromises()
    expect(w.get('[data-test="label-printing"]').text()).toContain('printing')
    expect(w.find('[data-test="label-failed"]').exists()).toBe(false)

    reply('POST /api/visitors/kiosk/visits', 201, { data: { visit_id: 'v2', label: 'failed' } })
    w.unmount()
    reply('GET /api/visitors/kiosk', 200, { data: view() })
    const v = await mountIt()
    await signIn(v)
    await readAll(v)
    await draw(v)
    await v.get('[data-test="submit"]').trigger('click')
    await flushPromises()
    expect(v.get('[data-test="label-failed"]').text()).toContain('ask a member')
    expect(v.find('[data-test="label-printing"]').exists()).toBe(false)
  })

  it('says nothing about a label where labels are off', async () => {
    reply('GET /api/visitors/kiosk', 200, { data: view() })
    reply('POST /api/visitors/kiosk/visits', 201, { data: { visit_id: 'v1', label: 'off' } })
    const w = await mountIt()
    await signIn(w)
    await readAll(w)
    await draw(w)
    await w.get('[data-test="submit"]').trigger('click')
    await flushPromises()
    expect(w.find('[data-test="label-printing"]').exists()).toBe(false)
    expect(w.find('[data-test="label-failed"]').exists()).toBe(false)
  })

  it('clears itself for the next visitor after a visit', async () => {
    reply('GET /api/visitors/kiosk', 200, { data: view() })
    reply('POST /api/visitors/kiosk/visits', 201, { data: { visit_id: 'v1' } })
    const w = await mountIt()
    vi.useFakeTimers()
    await signIn(w)
    await readAll(w)
    await draw(w)
    await w.get('[data-test="submit"]').trigger('click')
    await flushPromises()
    expect(w.find('[data-test="done"]').exists()).toBe(true)
    vi.advanceTimersByTime(8000)
    await flushPromises()
    expect(w.find('[data-test="welcome"]').exists()).toBe(true)
    await w.get('[data-test="start"]').trigger('click')
    expect((w.get('#visitor-name').element as HTMLInputElement).value).toBe('')
  })

  it('wipes an unfinished sign-in left alone', async () => {
    reply('GET /api/visitors/kiosk', 200, { data: view() })
    const w = await mountIt()
    vi.useFakeTimers()
    await signIn(w, 'Someone')
    window.dispatchEvent(new Event('keydown'))
    vi.advanceTimersByTime(2 * 60 * 1000)
    await flushPromises()
    expect(w.find('[data-test="welcome"]').exists()).toBe(true)
    await w.get('[data-test="start"]').trigger('click')
    expect((w.get('#visitor-name').element as HTMLInputElement).value).toBe('')
  })

  it('has a guardian sign for a minor', async () => {
    reply('GET /api/visitors/kiosk', 200, { data: view() })
    reply('POST /api/visitors/kiosk/visits', 201, { data: { visit_id: 'v1' } })
    const w = await mountIt()
    await signIn(w, 'Ada')
    await w.get('[data-test="minor-yes"]').setValue(true)
    await w.get('#guardian-name').setValue('Grace')
    await readAll(w)
    expect(w.get('[data-test="sign"] h2').text()).toBe('Grace, please sign for Ada')
    await draw(w)
    await w.get('[data-test="submit"]').trigger('click')
    await flushPromises()
    expect(sent.at(-1).body).toMatchObject({ minor: true, guardian_name: 'Grace' })
  })

  it('turns a minor away where the space does', async () => {
    reply('GET /api/visitors/kiosk', 200, { data: view({ minors: 'refuse' }) })
    const w = await mountIt()
    await signIn(w, 'Ada')
    await w.get('[data-test="minor-yes"]').setValue(true)
    expect(w.get('[data-test="refused"]').text()).toBe('Come with a member.')
    expect(w.find('#guardian-name').exists()).toBe(false)
    await w.get('[data-test="details"]').trigger('submit')
    await flushPromises()
    expect(w.find('[data-test="document"]').exists()).toBe(false)
  })

  it('shows the new documents when they changed during the visit', async () => {
    const changed = [{ ...docs[0], version_id: 'v-rules-2', sha256: 'd'.repeat(64) }]
    reply('GET /api/visitors/kiosk', 200, { data: view() })
    reply('POST /api/visitors/kiosk/visits', 409, { error: 'changed' })
    reply('GET /api/visitors/kiosk', 200, { data: view({ documents: changed }) })
    const w = await mountIt()
    await signIn(w)
    await readAll(w)
    await draw(w)
    await w.get('[data-test="submit"]').trigger('click')
    await flushPromises()
    expect(w.get('[data-test="error"]').text()).toContain('documents changed')
    expect(w.get('[data-test="document"] h2').text()).toBe('Guest expectations')
    await w.get('[data-test="agree"]').trigger('click')
    await flushPromises()
    expect(w.find('[data-test="sign"]').exists()).toBe(true)
    // What they typed carried through: the second try is still theirs.
    reply('POST /api/visitors/kiosk/visits', 201, { data: { visit_id: 'v1' } })
    await draw(w)
    await w.get('[data-test="submit"]').trigger('click')
    await flushPromises()
    expect(lastVisit()?.body).toMatchObject({
      name: 'Ada Lovelace',
      answers: [{ version_id: 'v-rules-2', sha256: 'd'.repeat(64), answer: 'agreed' }],
    })
  })

  it('sends no guardian for a visitor who changed their answer to not a minor', async () => {
    reply('GET /api/visitors/kiosk', 200, { data: view() })
    reply('POST /api/visitors/kiosk/visits', 201, { data: { visit_id: 'v1' } })
    const w = await mountIt()
    await signIn(w, 'Ada')
    await w.get('[data-test="minor-yes"]').setValue(true)
    await w.get('#guardian-name').setValue('Grace')
    await w.findAll('input[type="radio"]')[0]?.setValue(true)
    await readAll(w)
    await draw(w)
    await w.get('[data-test="submit"]').trigger('click')
    await flushPromises()
    expect(lastVisit()?.body).toMatchObject({ minor: false, guardian_name: null })
  })

  it('will not take an agreement before the document is read to its end', async () => {
    reply('GET /api/visitors/kiosk', 200, { data: view() })
    const tall = { scrollHeight: 1000, clientHeight: 100 }
    const realH = Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'scrollHeight')
    const realC = Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'clientHeight')
    Object.defineProperty(HTMLElement.prototype, 'scrollHeight', {
      configurable: true,
      get: () => tall.scrollHeight,
    })
    Object.defineProperty(HTMLElement.prototype, 'clientHeight', {
      configurable: true,
      get: () => tall.clientHeight,
    })
    try {
      const w = await mountIt()
      await signIn(w)
      await w.get('[data-test="details"]').trigger('submit')
      await flushPromises()
      const agree = w.get('[data-test="agree"]')
      expect(agree.attributes('disabled')).toBeDefined()
      const body = w.get('[data-test="document-body"]')
      ;(body.element as HTMLElement).scrollTop = 900
      await body.trigger('scroll')
      expect(agree.attributes('disabled')).toBeUndefined()
    } finally {
      if (realH) Object.defineProperty(HTMLElement.prototype, 'scrollHeight', realH)
      else Reflect.deleteProperty(HTMLElement.prototype, 'scrollHeight')
      if (realC) Object.defineProperty(HTMLElement.prototype, 'clientHeight', realC)
      else Reflect.deleteProperty(HTMLElement.prototype, 'clientHeight')
    }
  })
})

describe('VisitorKioskView: the security photo', () => {
  let stopped: number
  let realWidth: PropertyDescriptor | undefined
  beforeEach(() => {
    localStorage.setItem('css-visitor-kiosk-token', 'TOKEN')
    stopped = 0
    vi.spyOn(HTMLMediaElement.prototype, 'play').mockResolvedValue(undefined)
    realWidth = Object.getOwnPropertyDescriptor(HTMLVideoElement.prototype, 'videoWidth')
    Object.defineProperty(HTMLVideoElement.prototype, 'videoWidth', {
      configurable: true,
      get: () => 1280,
    })
    Object.defineProperty(HTMLVideoElement.prototype, 'videoHeight', {
      configurable: true,
      get: () => 720,
    })
  })
  afterEach(() => {
    if (realWidth) Object.defineProperty(HTMLVideoElement.prototype, 'videoWidth', realWidth)
    else Reflect.deleteProperty(HTMLVideoElement.prototype, 'videoWidth')
    Reflect.deleteProperty(HTMLVideoElement.prototype, 'videoHeight')
    Reflect.deleteProperty(navigator, 'mediaDevices')
  })
  const camera = (getUserMedia: () => Promise<unknown>) => {
    const spy = vi.fn(getUserMedia)
    Object.defineProperty(navigator, 'mediaDevices', {
      configurable: true,
      value: { getUserMedia: spy },
    })
    return spy
  }
  const aStream = () =>
    Promise.resolve({ getTracks: () => [{ stop: () => (stopped += 1) }] } as unknown as MediaStream)

  async function visitWith(takePhoto: boolean) {
    reply('GET /api/visitors/kiosk', 200, { data: view({ take_photo: takePhoto }) })
    reply('POST /api/visitors/kiosk/visits', 201, { data: { visit_id: 'v1' } })
    const w = await mountIt()
    await signIn(w)
    await readAll(w)
    await flushPromises()
    await draw(w)
    await w.get('[data-test="submit"]').trigger('click')
    await flushPromises()
    return { w, body: lastVisit()?.body as Record<string, unknown> }
  }

  it('takes one, with no preview, and lets the camera go', async () => {
    camera(aStream)
    const { w, body } = await visitWith(true)
    expect(body.photo_status).toBe('taken')
    expect(body.photo).toBe('/9j/PHOTO')
    expect(stopped).toBe(1)
    expect(w.html()).not.toContain('<video class="w-full')
  })

  it('records a camera refused, and the visit goes on', async () => {
    camera(() => Promise.reject(Object.assign(new Error('no'), { name: 'NotAllowedError' })))
    const { body } = await visitWith(true)
    expect(body).toMatchObject({ photo_status: 'denied', photo: null })
    expect(lastVisit()?.url).toBe('/api/visitors/kiosk/visits')
  })

  it('records no camera at all', async () => {
    const { body } = await visitWith(true)
    expect(body).toMatchObject({ photo_status: 'unavailable', photo: null })
  })

  it('takes none, and asks for no camera, at a kiosk that does not take photos', async () => {
    const asked = camera(aStream)
    const { body } = await visitWith(false)
    expect(asked).not.toHaveBeenCalled()
    expect(body).not.toHaveProperty('photo_status')
    expect(body).not.toHaveProperty('photo')
  })
})

describe('VisitorKioskView: a card at the reader', () => {
  beforeEach(() => {
    localStorage.setItem('css-visitor-kiosk-token', 'TOKEN')
    vi.useFakeTimers({ toFake: ['setInterval', 'clearInterval'] })
  })
  const tap = async (body: unknown) => {
    reply('GET /api/visitors/kiosk/tap', 200, { data: body })
    vi.advanceTimersByTime(1500)
    await flushPromises()
  }

  it('recognizes a member, and asks only what they have not agreed to', async () => {
    reply('GET /api/visitors/kiosk', 200, { data: view() })
    reply('POST /api/visitors/kiosk/visits', 201, { data: { visit_id: 'v1', label: 'off' } })
    const w = await mountIt()
    await tap({ id: 't1', known: true, first_name: 'Ada', carried: ['v-rules'] })
    expect(w.get('[data-test="document"] h2').text()).toBe('Image consent')
    await w.get('[data-test="no"]').trigger('click')
    await flushPromises()
    await w.get('[data-test="continue"]').trigger('click')
    await flushPromises()
    await draw(w)
    await w.get('[data-test="submit"]').trigger('click')
    await flushPromises()
    expect(lastVisit()?.body).toMatchObject({
      tap_id: 't1',
      answers: [
        { version_id: 'v-photos', sha256: 'b'.repeat(64), answer: 'no' },
        { version_id: 'v-camera', sha256: 'c'.repeat(64), answer: 'shown' },
      ],
    })
    expect(lastVisit()?.body).not.toHaveProperty('host_tap_id')
    expect(w.get('[data-test="done"]').text()).toContain('Thanks, Ada.')
  })

  it('goes straight to the signature when everything is carried', async () => {
    reply('GET /api/visitors/kiosk', 200, { data: view() })
    const w = await mountIt()
    await tap({
      id: 't1',
      known: true,
      first_name: 'Ada',
      carried: ['v-rules', 'v-photos', 'v-camera'],
    })
    expect(w.find('[data-test="sign"]').exists()).toBe(true)
  })

  it('says a card it does not know, and lets them sign in instead', async () => {
    reply('GET /api/visitors/kiosk', 200, { data: view() })
    const w = await mountIt()
    await tap({ id: 't1', known: false })
    expect(w.get('[data-test="error"]').text()).toContain('not known here')
    expect(w.find('[data-test="welcome"]').exists()).toBe(true)
  })

  it('waits for the member visited to tap, where the kiosk requires it', async () => {
    reply('GET /api/visitors/kiosk', 200, { data: view({ host_tap: 'required' }) })
    reply('POST /api/visitors/kiosk/visits', 201, { data: { visit_id: 'v1' } })
    const w = await mountIt()
    await signIn(w)
    await w.get('[data-test="details"]').trigger('submit')
    await flushPromises()
    expect(w.find('[data-test="host"]').exists()).toBe(true)
    expect(w.find('[data-test="skip-host"]').exists()).toBe(false)
    await tap({ id: 'h1', known: true, first_name: 'Grace', carried: [] })
    expect(w.find('[data-test="document"]').exists()).toBe(true)
    await w.get('[data-test="agree"]').trigger('click')
    await flushPromises()
    await w.get('[data-test="yes"]').trigger('click')
    await flushPromises()
    await w.get('[data-test="continue"]').trigger('click')
    await flushPromises()
    await draw(w)
    await w.get('[data-test="submit"]').trigger('click')
    await flushPromises()
    expect(lastVisit()?.body).toMatchObject({ name: 'Ada Lovelace', host_tap_id: 'h1' })
    expect(lastVisit()?.body).not.toHaveProperty('tap_id')
  })

  it('lets a visitor say nobody in particular, where the host is optional', async () => {
    reply('GET /api/visitors/kiosk', 200, { data: view({ host_tap: 'optional' }) })
    const w = await mountIt()
    await signIn(w)
    await w.get('[data-test="details"]').trigger('submit')
    await flushPromises()
    await w.get('[data-test="skip-host"]').trigger('click')
    await flushPromises()
    expect(w.find('[data-test="document"]').exists()).toBe(true)
  })
})

describe('VisitorKioskView: signing up, passes and cards', () => {
  beforeEach(() => {
    localStorage.setItem('css-visitor-kiosk-token', 'TOKEN')
    decode.mockReset()
  })
  afterEach(() => Reflect.deleteProperty(navigator, 'mediaDevices'))

  it('offers an anonymous visitor a sign-up code on their own phone', async () => {
    reply('GET /api/visitors/kiosk', 200, { data: view() })
    reply('POST /api/visitors/kiosk/visits', 201, {
      data: { visit_id: 'v1', label: 'off', sign_up_url: 'https://css.example/register?claim=C' },
    })
    const w = await mountIt()
    await signIn(w)
    await readAll(w)
    await draw(w)
    await w.get('[data-test="submit"]').trigger('click')
    await flushPromises()
    expect(w.get('[data-test="sign-up"] img').attributes('src')).toBe(
      'data:qr,https://css.example/register?claim=C'
    )
    expect(w.find('[data-test="register-card"]').exists()).toBe(false)
  })

  it('reads a pass from the camera, and recognizes its member', async () => {
    vi.useFakeTimers({ toFake: ['setInterval', 'clearInterval'] })
    vi.spyOn(HTMLMediaElement.prototype, 'play').mockResolvedValue(undefined)
    Object.defineProperty(HTMLVideoElement.prototype, 'videoWidth', {
      configurable: true,
      get: () => 640,
    })
    let stopped = 0
    Object.defineProperty(navigator, 'mediaDevices', {
      configurable: true,
      value: {
        getUserMedia: vi.fn(() =>
          Promise.resolve({ getTracks: () => [{ stop: () => (stopped += 1) }] })
        ),
      },
    })
    decode.mockReturnValueOnce(null).mockReturnValue({ data: 'csspass:SECRET' })
    reply('GET /api/visitors/kiosk', 200, { data: view() })
    reply('POST /api/visitors/kiosk/pass', 200, {
      data: {
        id: 't1',
        known: true,
        first_name: 'Ada',
        carried: ['v-rules', 'v-photos', 'v-camera'],
        verified: true,
      },
    })
    try {
      const w = await mountIt()
      await w.get('[data-test="show-pass"]').trigger('click')
      await flushPromises()
      expect(w.find('[data-test="scan"]').exists()).toBe(true)
      vi.advanceTimersByTime(300)
      await flushPromises()
      expect(sent.some((r) => r.url === '/api/visitors/kiosk/pass')).toBe(false)
      vi.advanceTimersByTime(300)
      await flushPromises()
      expect(sent.find((r) => r.url === '/api/visitors/kiosk/pass')?.body).toEqual({
        code: 'csspass:SECRET',
      })
      expect(stopped).toBe(1)
      expect(w.find('[data-test="sign"]').exists()).toBe(true)
    } finally {
      Reflect.deleteProperty(HTMLVideoElement.prototype, 'videoWidth')
    }
  })

  it('says a pass that did not work, and goes back', async () => {
    vi.useFakeTimers({ toFake: ['setInterval', 'clearInterval'] })
    vi.spyOn(HTMLMediaElement.prototype, 'play').mockResolvedValue(undefined)
    Object.defineProperty(HTMLVideoElement.prototype, 'videoWidth', {
      configurable: true,
      get: () => 640,
    })
    Object.defineProperty(navigator, 'mediaDevices', {
      configurable: true,
      value: { getUserMedia: vi.fn(() => Promise.resolve({ getTracks: () => [] })) },
    })
    decode.mockReturnValue({ data: 'csspass:OLD' })
    reply('GET /api/visitors/kiosk', 200, { data: view() })
    reply('POST /api/visitors/kiosk/pass', 400, {
      error: 'That pass is not known here, or has been replaced',
    })
    try {
      const w = await mountIt()
      await w.get('[data-test="show-pass"]').trigger('click')
      await flushPromises()
      vi.advanceTimersByTime(300)
      await flushPromises()
      expect(w.find('[data-test="welcome"]').exists()).toBe(true)
      expect(w.get('[data-test="error"]').text()).toContain('replaced')
    } finally {
      Reflect.deleteProperty(HTMLVideoElement.prototype, 'videoWidth')
    }
  })

  it('ignores a code that is not a pass', async () => {
    vi.useFakeTimers({ toFake: ['setInterval', 'clearInterval'] })
    vi.spyOn(HTMLMediaElement.prototype, 'play').mockResolvedValue(undefined)
    Object.defineProperty(HTMLVideoElement.prototype, 'videoWidth', {
      configurable: true,
      get: () => 640,
    })
    Object.defineProperty(navigator, 'mediaDevices', {
      configurable: true,
      value: { getUserMedia: vi.fn(() => Promise.resolve({ getTracks: () => [] })) },
    })
    decode.mockReturnValue({ data: 'https://example.org' })
    reply('GET /api/visitors/kiosk', 200, { data: view() })
    try {
      const w = await mountIt()
      await w.get('[data-test="show-pass"]').trigger('click')
      await flushPromises()
      vi.advanceTimersByTime(900)
      await flushPromises()
      expect(sent.some((r) => r.url === '/api/visitors/kiosk/pass')).toBe(false)
      expect(w.find('[data-test="scan"]').exists()).toBe(true)
    } finally {
      Reflect.deleteProperty(HTMLVideoElement.prototype, 'videoWidth')
    }
  })

  async function recognizedVisit(tap: Record<string, unknown>) {
    vi.useFakeTimers({ toFake: ['setInterval', 'clearInterval'] })
    reply('GET /api/visitors/kiosk', 200, { data: view() })
    reply('POST /api/visitors/kiosk/visits', 201, {
      data: { visit_id: 'v1', label: 'off', sign_up_url: null },
    })
    const w = await mountIt()
    reply('GET /api/visitors/kiosk/tap', 200, {
      data: {
        id: 't1',
        known: true,
        first_name: 'Ada',
        carried: ['v-rules', 'v-photos', 'v-camera'],
        ...tap,
      },
    })
    vi.advanceTimersByTime(1500)
    await flushPromises()
    await draw(w)
    await w.get('[data-test="submit"]').trigger('click')
    await flushPromises()
    return w
  }

  it('lets a verified member register a card after their visit', async () => {
    const w = await recognizedVisit({ verified: true })
    expect(w.find('[data-test="sign-up"]').exists()).toBe(false)
    expect(w.find('[data-test="print-pass"]').exists()).toBe(false)
    reply('POST /api/visitors/kiosk/register-card', 200, { data: { waiting: true } })
    await w.get('[data-test="register-card"]').trigger('click')
    await flushPromises()
    expect(
      sent.find((r) => r.url === '/api/visitors/kiosk/register-card' && r.method === 'POST')?.body
    ).toEqual({ tap_id: 't1' })
    expect(w.get('[data-test="extra"]').text()).toContain('Tap the card')
    reply('GET /api/visitors/kiosk/register-card', 200, { data: { outcome: 'waiting' } })
    reply('GET /api/visitors/kiosk/register-card', 200, { data: { outcome: 'registered' } })
    vi.advanceTimersByTime(1500)
    await flushPromises()
    expect(w.get('[data-test="extra"]').text()).toContain('Tap the card')
    vi.advanceTimersByTime(1500)
    await flushPromises()
    expect(w.get('[data-test="extra"]').text()).toBe('Your card is registered.')
  })

  it('says a card already registered, without whose', async () => {
    const w = await recognizedVisit({ verified: true })
    reply('POST /api/visitors/kiosk/register-card', 200, { data: { waiting: true } })
    await w.get('[data-test="register-card"]').trigger('click')
    await flushPromises()
    reply('GET /api/visitors/kiosk/register-card', 200, { data: { outcome: 'taken' } })
    vi.advanceTimersByTime(1500)
    await flushPromises()
    expect(w.get('[data-test="extra"]').text()).toContain('already registered')
  })

  it('prints a verified member a new pass, where the kiosk can', async () => {
    const w = await recognizedVisit({ verified: true, can_print_pass: true })
    reply('POST /api/visitors/kiosk/print-pass', 200, { data: { label: 'printed' } })
    await w.get('[data-test="print-pass"]').trigger('click')
    await flushPromises()
    expect(sent.find((r) => r.url === '/api/visitors/kiosk/print-pass')?.body).toEqual({
      tap_id: 't1',
    })
    expect(w.get('[data-test="extra"]').text()).toContain('old pass no longer works')
  })

  it('offers a member who has not verified their email neither', async () => {
    const w = await recognizedVisit({ verified: false, can_print_pass: false })
    expect(w.find('[data-test="register-card"]').exists()).toBe(false)
    expect(w.find('[data-test="print-pass"]').exists()).toBe(false)
  })

  // #298: the kiosk does not ask a member to sign; it says their door access
  // waits on the waiver, and where to sign it -- the QR code carries the link.
  it('tells a member waiting on onboarding where to sign, after their visit', async () => {
    const link = 'https://space.example/onboarding'
    const w = await recognizedVisit({ onboarding_waiting: true, onboarding_link: link })
    const notice = w.get('[data-test="onboarding-waits"]')
    expect(notice.text()).toContain('waiting on the membership waiver')
    expect(notice.text()).toContain(link)
    expect(notice.get('img').attributes('src')).toBe(`data:qr,${link}`)
    // Their visit was recorded all the same.
    expect(w.get('[data-test="done"]').text()).toContain('Thanks, Ada.')
  })

  it('says nothing about onboarding to a member who is not waiting', async () => {
    const w = await recognizedVisit({ onboarding_waiting: false, onboarding_link: null })
    expect(w.find('[data-test="onboarding-waits"]').exists()).toBe(false)
    // Nor to one the server sent a link with but did not say waits.
    const odd = await recognizedVisit({ onboarding_link: 'https://space.example/onboarding' })
    expect(odd.find('[data-test="onboarding-waits"]').exists()).toBe(false)
  })
})
