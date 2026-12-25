<template>
  <div class="min-h-screen bg-base-200 flex items-center justify-center p-4" data-test="kiosk">
    <div class="card w-full max-w-2xl bg-base-100 shadow-xl">
      <div class="card-body gap-4">
        <div v-if="error" class="alert alert-error" role="alert" data-test="error">
          <span>{{ error }}</span>
        </div>

        <!-- This screen is not yet a kiosk's display -->
        <form v-if="step === 'pair'" class="space-y-3" data-test="pair" @submit.prevent="pair">
          <h1 class="text-2xl font-bold">Set up this screen as a visitor kiosk</h1>
          <p class="text-base-content/70">
            An admin makes a pairing code under Admin → Visitors. Enter it here, then they choose
            this screen as the kiosk's display.
          </p>
          <label class="form-control">
            <span class="label-text">Pairing code</span>
            <input id="pair-code" v-model="pairCode" class="input input-bordered" required />
          </label>
          <label class="form-control">
            <span class="label-text">A name for this screen</span>
            <input id="pair-name" v-model="pairName" class="input input-bordered" required />
          </label>
          <button class="btn btn-primary" type="submit" :disabled="busy">Pair this screen</button>
        </form>

        <div v-else-if="step === 'unbound'" class="space-y-3" data-test="unbound">
          <h1 class="text-2xl font-bold">Paired</h1>
          <p>
            This screen is paired as <strong>{{ pairedName || 'a kiosk display' }}</strong
            >. An admin now chooses it as a kiosk's display under Admin → Visitors.
          </p>
          <button class="btn" @click="load">It's done; check again</button>
        </div>

        <div v-else-if="step === 'loading'" class="flex justify-center py-12">
          <span class="loading loading-spinner loading-lg"></span>
        </div>

        <div v-else-if="step === 'welcome'" class="text-center space-y-6" data-test="welcome">
          <h1 class="text-3xl font-bold">Welcome to {{ view?.kiosk.name }}</h1>
          <p class="text-lg">Visiting? Please sign in here. It takes a minute or two.</p>
          <button class="btn btn-primary btn-lg" data-test="start" @click="start">Sign in</button>
          <p class="text-base-content/70">Been before, with a card? Tap it on the reader.</p>
          <button class="btn" data-test="show-pass" @click="startPassScan">
            I have a pass to show
          </button>
        </div>

        <div v-else-if="step === 'scan'" class="text-center space-y-4" data-test="scan">
          <h2 class="text-2xl font-bold">Hold your pass up to the camera</h2>
          <video ref="scanVideo" class="w-full max-w-md mx-auto rounded" muted playsinline></video>
          <button class="btn" data-test="cancel-scan" @click="stopPassScan(true)">Cancel</button>
        </div>

        <div v-else-if="step === 'host'" class="text-center space-y-4" data-test="host">
          <h2 class="text-2xl font-bold">
            {{ member ? `Welcome back, ${member.firstName}.` : '' }} Who are you visiting?
          </h2>
          <p class="text-lg">Ask the member you are visiting to tap their card on the reader.</p>
          <button
            v-if="view?.host_tap === 'optional'"
            class="btn"
            data-test="skip-host"
            @click="toDocuments"
          >
            Nobody in particular
          </button>
        </div>

        <form
          v-else-if="step === 'details'"
          class="space-y-3"
          data-test="details"
          @submit.prevent="refused || afterIdentity()"
        >
          <h2 class="text-2xl font-bold">About you</h2>
          <label class="form-control">
            <span class="label-text">Your name</span>
            <input id="visitor-name" v-model="form.name" class="input input-bordered" required />
          </label>
          <label v-if="view?.ask_email !== 'off'" class="form-control">
            <span class="label-text"
              >Email{{ view?.ask_email === 'optional' ? ' (optional)' : '' }}</span
            >
            <input
              id="visitor-email"
              v-model="form.email"
              type="email"
              class="input input-bordered"
              :required="view?.ask_email === 'required'"
            />
          </label>
          <label v-if="view?.ask_phone !== 'off'" class="form-control">
            <span class="label-text"
              >Phone{{ view?.ask_phone === 'optional' ? ' (optional)' : '' }}</span
            >
            <input
              id="visitor-phone"
              v-model="form.phone"
              type="tel"
              class="input input-bordered"
              :required="view?.ask_phone === 'required'"
            />
          </label>
          <fieldset class="space-y-1">
            <legend class="label-text">{{ view?.minor_question }}</legend>
            <label class="label cursor-pointer justify-start gap-2">
              <input v-model="form.minor" type="radio" :value="false" class="radio" />
              <span>No</span>
            </label>
            <label class="label cursor-pointer justify-start gap-2">
              <input
                v-model="form.minor"
                type="radio"
                :value="true"
                class="radio"
                data-test="minor-yes"
              />
              <span>Yes</span>
            </label>
          </fieldset>
          <p v-if="refused" class="alert alert-warning" data-test="refused">
            {{ view?.minor_refusal }}
          </p>
          <label v-if="form.minor && !refused" class="form-control">
            <span class="label-text">Your parent or guardian's name (they sign for you)</span>
            <input
              id="guardian-name"
              v-model="form.guardian"
              class="input input-bordered"
              required
            />
          </label>
          <div class="flex justify-between">
            <button type="button" class="btn" @click="reset">Start over</button>
            <button class="btn btn-primary" type="submit" :disabled="refused">Next</button>
          </div>
        </form>

        <div v-else-if="step === 'document' && doc" class="space-y-3" data-test="document">
          <p class="text-sm text-base-content/60">{{ docIndex + 1 }} of {{ shownDocs.length }}</p>
          <h2 class="text-2xl font-bold">{{ doc.title }}</h2>
          <!-- Rendered by the server with comrak, raw HTML never passed through:
               see frontend/tests/structure/markdown-rendering.spec.ts. -->
          <!-- eslint-disable vue/no-v-html -->
          <div
            ref="docBody"
            class="prose max-w-none max-h-96 overflow-y-auto border rounded p-4"
            data-test="document-body"
            @scroll="checkRead"
            v-html="doc.html"
          ></div>
          <!-- eslint-enable vue/no-v-html -->
          <p v-if="!read" class="text-sm text-base-content/60">Scroll to the end to go on.</p>
          <div class="flex flex-wrap justify-end gap-2">
            <button class="btn" @click="reset">Start over</button>
            <template v-if="doc.kind === 'required'">
              <button
                class="btn btn-primary"
                :disabled="!read"
                data-test="agree"
                @click="answer('agreed')"
              >
                I agree
              </button>
            </template>
            <template v-else-if="doc.kind === 'choice'">
              <button class="btn" :disabled="!read" data-test="no" @click="answer('no')">No</button>
              <button
                class="btn btn-primary"
                :disabled="!read"
                data-test="yes"
                @click="answer('yes')"
              >
                Yes
              </button>
            </template>
            <button
              v-else
              class="btn btn-primary"
              :disabled="!read"
              data-test="continue"
              @click="answer('shown')"
            >
              Continue
            </button>
          </div>
        </div>

        <div v-else-if="step === 'sign'" class="space-y-3" data-test="sign">
          <h2 class="text-2xl font-bold">
            {{ form.minor ? `${form.guardian}, please sign for ${form.name}` : 'Please sign' }}
          </h2>
          <!-- The security photo: taken when they sign in, with no preview. -->
          <video ref="video" class="hidden" muted playsinline data-test="camera"></video>
          <canvas
            ref="pad"
            width="600"
            height="200"
            class="w-full border rounded paper touch-none"
            data-test="pad"
            @pointerdown="penDown"
            @pointermove="penMove"
            @pointerup="penUp"
            @pointerleave="penUp"
          ></canvas>
          <div class="flex justify-between">
            <button class="btn" data-test="clear" @click="clearPad">Clear</button>
            <button
              class="btn btn-primary"
              :disabled="!drawn || busy"
              data-test="submit"
              @click="submit"
            >
              Sign in
            </button>
          </div>
        </div>

        <div v-else-if="step === 'done'" class="text-center space-y-4" data-test="done">
          <h2 class="text-3xl font-bold">Thanks, {{ doneName }}. You're signed in.</h2>
          <p v-if="label === 'printed'" data-test="label-printing">Your name label is printing.</p>
          <p v-else-if="label === 'failed'" class="alert alert-warning" data-test="label-failed">
            Your name label did not print. Please ask a member for one.
          </p>
          <p>Enjoy your visit.</p>
          <!-- #298: the kiosk does not ask a member to sign; it says where. -->
          <div
            v-if="doneMember?.onboardingLink"
            role="status"
            class="alert alert-warning flex flex-col items-center gap-2"
            data-test="onboarding-waits"
          >
            <p class="font-semibold">Your door access is waiting on the membership waiver.</p>
            <img v-if="onboardingQr" :src="onboardingQr" alt="Finish onboarding" class="w-40" />
            <p class="text-sm">
              Scan this to sign it on your phone, or go to {{ doneMember.onboardingLink }}
            </p>
          </div>
          <div v-if="signUpQr" class="flex flex-col items-center gap-2" data-test="sign-up">
            <img :src="signUpQr" alt="Sign up" class="w-40" />
            <p class="text-sm">
              Want to be recognized next time? Scan this to sign up on your phone.
            </p>
          </div>
          <div v-if="doneMember?.verified" class="flex flex-wrap justify-center gap-2">
            <button class="btn btn-sm" data-test="register-card" @click="registerCard">
              Register a card
            </button>
            <button
              v-if="doneMember.canPrintPass"
              class="btn btn-sm"
              data-test="print-pass"
              @click="printPass"
            >
              Print my pass
            </button>
          </div>
          <p v-if="extra" class="font-semibold" data-test="extra">{{ extra }}</p>
        </div>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, reactive, ref } from 'vue'
import jsQR from 'jsqr'
import QRCode from 'qrcode'
import { paperColour } from '@/themes/paper'

interface KioskDocument {
  slug: string
  version_id: string
  title: string
  kind: 'required' | 'choice' | 'notice'
  html: string
  sha256: string
}
interface KioskView {
  kiosk: { id: string; name: string }
  /** Take a security photo on sign-in: set on the kiosk, and its notice current. */
  take_photo: boolean
  /** Whether the member being visited taps their card (part 4a). */
  host_tap: 'off' | 'optional' | 'required'
  documents: KioskDocument[]
  ask_email: 'off' | 'optional' | 'required'
  ask_phone: 'off' | 'optional' | 'required'
  minors: 'guardian' | 'refuse'
  minor_question: string
  minor_refusal: string
}
type Step =
  | 'pair'
  | 'unbound'
  | 'loading'
  | 'welcome'
  | 'details'
  | 'host'
  | 'scan'
  | 'document'
  | 'sign'
  | 'done'

/** Where this screen keeps its device token: the one thing it remembers. */
const TOKEN_KEY = 'css-visitor-kiosk-token'
const NAME_KEY = 'css-visitor-kiosk-name'
/** An unfinished sign-in is wiped after this long untouched. */
const IDLE_MS = 2 * 60 * 1000
/** How long the thank-you stays up before the next visitor. */
const DONE_MS = 8 * 1000

const step = ref<Step>('loading')
const view = ref<KioskView | null>(null)
const error = ref('')
const busy = ref(false)
const pairCode = ref('')
const pairName = ref('')
const pairedName = ref(localStorage.getItem(NAME_KEY) || '')
const blank = () => ({ name: '', email: '', phone: '', minor: false, guardian: '' })
const form = reactive(blank())
const answers = ref<{ version_id: string; sha256: string; answer: string }[]>([])
const docIndex = ref(0)
const read = ref(false)
const docBody = ref<HTMLElement | null>(null)
const pad = ref<HTMLCanvasElement | null>(null)
const drawn = ref(false)
const doneName = ref('')
/** How the name label went, as the server says: printed, failed or off. */
const label = ref<'printed' | 'failed' | 'off'>('off')
let pen = false
const video = ref<HTMLVideoElement | null>(null)
let stream: MediaStream | null = null
/** How the camera stands: 'ready' to take a picture, or why it cannot. */
let camera: 'ready' | 'denied' | 'unavailable' = 'unavailable'
/** The widest the photo is kept: a record of who it was, not a portrait. */
const PHOTO_WIDTH = 640
let idleTimer: ReturnType<typeof setTimeout> | undefined
let doneTimer: ReturnType<typeof setTimeout> | undefined

/** A member recognized by their card (part 4a): what they need not answer again. */
type Member = {
  tapId: string
  firstName: string
  carried: string[]
  verified: boolean
  canPrintPass: boolean
  /** #298: where to finish onboarding, when their door access waits on it. */
  onboardingLink: string | null
}
const member = ref<Member | null>(null)
/** The member just signed in, for what the done screen offers them (part 4b). */
const doneMember = ref<Member | null>(null)
/** A QR code to sign up from, after an anonymous visit. */
const signUpQr = ref('')
/** #298: a QR code to finish onboarding from, for a member whose access waits. */
const onboardingQr = ref('')
/** What became of a card registration or a pass printed, said on the done screen. */
const extra = ref('')
const scanVideo = ref<HTMLVideoElement | null>(null)
let scanStream: MediaStream | null = null
let scanTimer: ReturnType<typeof setInterval> | undefined
let outcomePoll: ReturnType<typeof setInterval> | undefined
/** The member being visited, when the kiosk asks. */
const host = ref<{ tapId: string; firstName: string } | null>(null)
/** The documents this visitor is asked: all, less what a member carries. */
const shownDocs = computed(() =>
  (view.value?.documents ?? []).filter((d) => !member.value?.carried.includes(d.version_id))
)
const doc = computed(() => shownDocs.value[docIndex.value] ?? null)
/** How often the screen asks whether a card was tapped, while it waits for one. */
const TAP_POLL_MS = 1500
let tapPoll: ReturnType<typeof setInterval> | undefined
const refused = computed(() => form.minor && view.value?.minors === 'refuse')

function token(): string | null {
  return localStorage.getItem(TOKEN_KEY)
}

async function call(method: string, path: string, body?: unknown) {
  const res = await fetch(path, {
    method,
    headers: {
      'Content-Type': 'application/json',
      ...(token() ? { Authorization: `Bearer ${token()}` } : {}),
    },
    body: body === undefined ? undefined : JSON.stringify(body),
  })
  const json = await res.json().catch(() => null)
  return { status: res.status, json }
}

/** Ask for the camera, if this kiosk takes photos. Never fails the visit. */
async function startCamera() {
  camera = 'unavailable'
  if (!view.value?.take_photo || !navigator.mediaDevices?.getUserMedia) return
  try {
    stream = await navigator.mediaDevices.getUserMedia({
      video: { facingMode: 'user' },
      audio: false,
    })
    if (video.value) {
      video.value.srcObject = stream
      await video.value.play()
    }
    camera = 'ready'
  } catch (e) {
    camera = (e as { name?: string }).name === 'NotAllowedError' ? 'denied' : 'unavailable'
    stopCamera()
  }
}

function stopCamera() {
  stream?.getTracks().forEach((t) => t.stop())
  stream = null
  if (video.value) video.value.srcObject = null
}

/** One frame, scaled down, as base64 JPEG; null when there is none to take. */
function capture(): string | null {
  const v = video.value
  if (!v || !v.videoWidth) return null
  const scale = Math.min(1, PHOTO_WIDTH / v.videoWidth)
  const c = document.createElement('canvas')
  c.width = Math.round(v.videoWidth * scale)
  c.height = Math.round(v.videoHeight * scale)
  const ctx = c.getContext('2d')
  if (!ctx) return null
  ctx.drawImage(v, 0, 0, c.width, c.height)
  return c.toDataURL('image/jpeg', 0.7).replace(/^data:image\/jpeg;base64,/, '')
}

/** Back to a blank screen: nothing of the last visitor stays. */
function reset() {
  stopCamera()
  stopPassScan(false)
  clearInterval(outcomePoll)
  member.value = null
  doneMember.value = null
  signUpQr.value = ''
  onboardingQr.value = ''
  extra.value = ''
  host.value = null
  Object.assign(form, blank())
  answers.value = []
  docIndex.value = 0
  drawn.value = false
  error.value = ''
  step.value = view.value ? 'welcome' : 'loading'
}

function touch() {
  clearTimeout(idleTimer)
  idleTimer = setTimeout(() => {
    if (step.value !== 'pair' && step.value !== 'unbound') reset()
  }, IDLE_MS)
}

async function load() {
  error.value = ''
  if (!token()) {
    step.value = 'pair'
    return
  }
  step.value = 'loading'
  const r = await call('GET', '/api/visitors/kiosk')
  if (r.status === 200 && r.json?.data) {
    view.value = r.json.data as KioskView
    reset()
  } else if (r.status === 401) {
    localStorage.removeItem(TOKEN_KEY)
    step.value = 'pair'
    error.value = 'This screen is no longer paired. Ask an admin for a new pairing code.'
  } else if (r.status === 403) {
    step.value = 'unbound'
  } else {
    step.value = 'unbound'
    error.value = r.json?.error || 'The kiosk could not be loaded'
  }
}

/** A made-up hardware address: a browser has none it can share. Locally administered. */
function madeUpMac(): string {
  const bytes = crypto.getRandomValues(new Uint8Array(6))
  bytes[0] = ((bytes[0] ?? 0) & 0xfe) | 0x02
  return Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join(':')
}

async function pair() {
  busy.value = true
  error.value = ''
  const r = await call('POST', '/api/devices/register', {
    device_code: pairCode.value.trim(),
    name: pairName.value.trim(),
    capabilities: { roles: ['kiosk'] },
    mac_address: madeUpMac(),
    software_version: 'browser',
    platform: 'other',
  })
  busy.value = false
  const t = r.json?.data?.auth_token ?? r.json?.auth_token
  if (r.status < 300 && t) {
    localStorage.setItem(TOKEN_KEY, t)
    localStorage.setItem(NAME_KEY, pairName.value.trim())
    pairedName.value = pairName.value.trim()
    await load()
  } else {
    error.value = r.json?.error || 'That pairing code did not work'
  }
}

function start() {
  if (!view.value?.documents.length) {
    error.value = 'This kiosk has nothing to sign yet. Please ask a member.'
    return
  }
  step.value = 'details'
}

interface KioskTap {
  id: string
  known: boolean
  first_name?: string
  carried?: string[]
  verified?: boolean
  can_print_pass?: boolean
  onboarding_waiting?: boolean
  onboarding_link?: string | null
}

/** A member recognized, by a card or a pass. */
function recognize(tap: KioskTap) {
  member.value = {
    tapId: tap.id,
    firstName: tap.first_name ?? '',
    carried: tap.carried ?? [],
    verified: !!tap.verified,
    canPrintPass: !!tap.can_print_pass,
    onboardingLink: tap.onboarding_waiting ? (tap.onboarding_link ?? null) : null,
  }
  afterIdentity()
}

/** Read a pass from the camera: shown to the visitor, as they asked for it. */
async function startPassScan() {
  error.value = ''
  if (!navigator.mediaDevices?.getUserMedia) {
    error.value = 'This screen has no camera. Please sign in instead.'
    return
  }
  try {
    scanStream = await navigator.mediaDevices.getUserMedia({ video: { facingMode: 'user' } })
  } catch {
    error.value = 'The camera did not start. Please sign in instead.'
    return
  }
  step.value = 'scan'
  await nextTick()
  if (scanVideo.value) {
    scanVideo.value.srcObject = scanStream
    await scanVideo.value.play()
  }
  scanTimer = setInterval(() => void scanFrame(), 300)
}

function stopPassScan(back: boolean) {
  clearInterval(scanTimer)
  scanStream?.getTracks().forEach((t) => t.stop())
  scanStream = null
  if (back) step.value = 'welcome'
}

async function scanFrame() {
  const v = scanVideo.value
  if (!v || !v.videoWidth) return
  const c = document.createElement('canvas')
  c.width = v.videoWidth
  c.height = v.videoHeight
  const ctx = c.getContext('2d')
  if (!ctx) return
  ctx.drawImage(v, 0, 0, c.width, c.height)
  const found = jsQR(ctx.getImageData(0, 0, c.width, c.height).data, c.width, c.height)
  if (!found?.data.startsWith('csspass:')) return
  stopPassScan(false)
  const r = await call('POST', '/api/visitors/kiosk/pass', { code: found.data })
  const tap = r.json?.data as KioskTap | undefined
  if (r.status === 200 && tap?.known) {
    recognize(tap)
  } else {
    step.value = 'welcome'
    error.value = r.json?.error || 'That pass did not work. Please sign in instead.'
  }
}

/** After a visit, a verified member's card: the next one tapped is theirs. */
async function registerCard() {
  if (!doneMember.value) return
  keepDone()
  const r = await call('POST', '/api/visitors/kiosk/register-card', {
    tap_id: doneMember.value.tapId,
  })
  if (r.status !== 200) {
    extra.value = r.json?.error || 'A card cannot be registered now.'
    return
  }
  extra.value = 'Tap the card on the reader now.'
  clearInterval(outcomePoll)
  outcomePoll = setInterval(() => void checkCard(), TAP_POLL_MS)
}

async function checkCard() {
  const o = await call('GET', '/api/visitors/kiosk/register-card')
  const outcome = o.json?.data?.outcome as string | undefined
  if (outcome === 'waiting' || !outcome) return
  clearInterval(outcomePoll)
  extra.value =
    outcome === 'registered'
      ? 'Your card is registered.'
      : outcome === 'taken'
        ? 'That card is already registered. Please use another.'
        : 'No card was tapped. Try again when you are ready.'
}

/** After a visit, a new pass on a name label; the old one stops working. */
async function printPass() {
  if (!doneMember.value) return
  keepDone()
  const r = await call('POST', '/api/visitors/kiosk/print-pass', {
    tap_id: doneMember.value.tapId,
  })
  extra.value =
    r.status === 200 && r.json?.data?.label === 'printed'
      ? 'Your pass is printing. Your old pass no longer works.'
      : r.json?.error || 'Your pass did not print. Please ask a member.'
}

/** Hold the done screen while a member does something there. */
function keepDone() {
  clearTimeout(doneTimer)
  doneTimer = setTimeout(reset, 60 * 1000)
}

/** After who they are: who they are visiting, where the kiosk asks. */
function afterIdentity() {
  if (view.value && view.value.host_tap !== 'off') step.value = 'host'
  else toDocuments()
}

/** A card at the reader, while the screen waits for one. */
async function pollTap() {
  if (step.value !== 'welcome' && step.value !== 'host') return
  const r = await call('GET', '/api/visitors/kiosk/tap')
  const tap = r.json?.data as KioskTap | null | undefined
  if (r.status !== 200 || !tap) return
  if (!tap.known) {
    error.value =
      step.value === 'host'
        ? 'That card is not known here. Please try another.'
        : 'That card is not known here. Please sign in instead.'
    return
  }
  error.value = ''
  if (step.value === 'welcome') {
    recognize(tap)
  } else {
    host.value = { tapId: tap.id, firstName: tap.first_name ?? '' }
    toDocuments()
  }
}

async function showDocument(i: number) {
  docIndex.value = i
  read.value = false
  step.value = 'document'
  await nextTick()
  checkRead()
}

function toDocuments() {
  if (refused.value) return
  answers.value = []
  if (shownDocs.value.length === 0) void toSign()
  else void showDocument(0)
}

async function toSign() {
  drawn.value = false
  step.value = 'sign'
  await nextTick()
  await startCamera()
}

/** Read to the end, or short enough that there is no end to scroll to. */
function checkRead() {
  const el = docBody.value
  if (!el || el.scrollTop + el.clientHeight >= el.scrollHeight - 4) read.value = true
}

async function answer(a: string) {
  const d = doc.value
  if (!d || !read.value) return
  answers.value.push({ version_id: d.version_id, sha256: d.sha256, answer: a })
  if (docIndex.value + 1 < shownDocs.value.length) {
    await showDocument(docIndex.value + 1)
  } else {
    await toSign()
  }
}

function at(c: HTMLCanvasElement, e: PointerEvent): [number, number] {
  const r = c.getBoundingClientRect()
  const sx = r.width ? c.width / r.width : 1
  const sy = r.height ? c.height / r.height : 1
  return [(e.clientX - r.left) * sx, (e.clientY - r.top) * sy]
}

function penDown(e: PointerEvent) {
  const c = pad.value
  const ctx = c?.getContext('2d')
  if (!c || !ctx) return
  pen = true
  const [x, y] = at(c, e)
  ctx.lineWidth = 3
  ctx.lineCap = 'round'
  ctx.strokeStyle = paperColour('--paper-ink')
  ctx.beginPath()
  ctx.moveTo(x, y)
}

function penMove(e: PointerEvent) {
  const c = pad.value
  const ctx = c?.getContext('2d')
  if (!pen || !c || !ctx) return
  const [x, y] = at(c, e)
  ctx.lineTo(x, y)
  ctx.stroke()
  drawn.value = true
}

function penUp() {
  pen = false
}

function clearPad() {
  const c = pad.value
  c?.getContext('2d')?.clearRect(0, 0, c.width, c.height)
  drawn.value = false
}

async function submit() {
  if (!drawn.value || !pad.value) return
  busy.value = true
  error.value = ''
  const png = pad.value.toDataURL('image/png').replace(/^data:image\/png;base64,/, '')
  let photo: string | null = null
  let photoStatus: string | undefined
  if (view.value?.take_photo) {
    photo = camera === 'ready' ? capture() : null
    photoStatus = photo ? 'taken' : camera === 'denied' ? 'denied' : 'unavailable'
  }
  stopCamera()
  const r = await call('POST', '/api/visitors/kiosk/visits', {
    name: form.name,
    email: form.email || null,
    phone: form.phone || null,
    minor: form.minor,
    guardian_name: form.minor ? form.guardian : null,
    answers: answers.value,
    ...(member.value ? { tap_id: member.value.tapId } : {}),
    ...(host.value ? { host_tap_id: host.value.tapId } : {}),
    signature: png,
    client_time: new Date().toISOString(),
    ...(photoStatus ? { photo_status: photoStatus, photo } : {}),
  })
  busy.value = false
  if (r.status === 201) {
    doneName.value = member.value?.firstName || (form.name.trim().split(/\s+/)[0] ?? '')
    doneMember.value = member.value
    const signUp = r.json?.data?.sign_up_url as string | undefined
    signUpQr.value = signUp ? await QRCode.toDataURL(signUp, { margin: 1, width: 200 }) : ''
    const onboarding = member.value?.onboardingLink
    onboardingQr.value = onboarding
      ? await QRCode.toDataURL(onboarding, { margin: 1, width: 200 })
      : ''
    label.value = (r.json?.data?.label as 'printed' | 'failed' | 'off' | undefined) ?? 'off'
    Object.assign(form, blank())
    answers.value = []
    step.value = 'done'
    clearTimeout(doneTimer)
    doneTimer = setTimeout(reset, DONE_MS)
  } else if (r.status === 409) {
    // The documents changed while this visitor was reading: show them the new ones.
    const keep = { ...form }
    await load()
    Object.assign(form, keep)
    error.value = 'The documents changed while you were signing in. Please read them again.'
    toDocuments()
  } else {
    error.value = r.json?.error || 'Signing in did not work. Please ask a member.'
  }
}

onMounted(() => {
  window.addEventListener('pointerdown', touch)
  window.addEventListener('keydown', touch)
  tapPoll = setInterval(() => void pollTap(), TAP_POLL_MS)
  void load()
})
onBeforeUnmount(() => {
  window.removeEventListener('pointerdown', touch)
  window.removeEventListener('keydown', touch)
  clearTimeout(idleTimer)
  clearTimeout(doneTimer)
  clearInterval(tapPoll)
  clearInterval(outcomePoll)
  stopPassScan(false)
})
</script>
