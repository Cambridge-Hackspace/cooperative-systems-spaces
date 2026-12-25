<template>
  <div class="container mx-auto max-w-3xl px-4 py-8 space-y-6">
    <header class="space-y-1">
      <p class="text-xs uppercase tracking-wide text-base-content/60">Sign the documents</p>
      <h1 class="text-3xl font-bold">{{ view?.step_name ?? 'Documents to sign' }}</h1>
      <p class="text-base-content/70">
        Read each document in full and sign it. Typing your name and drawing your signature count
        the same.
      </p>
    </header>

    <div v-if="loading" class="text-base-content/70">Loading…</div>
    <div v-else-if="loadError" role="alert" class="alert alert-error">{{ loadError }}</div>

    <template v-else-if="view">
      <ol class="grid gap-2 sm:grid-cols-2" aria-label="Documents" data-testid="sign-documents">
        <li
          v-for="d in view.documents"
          :key="d.document_id"
          class="rounded-lg border p-3"
          :class="d.signed ? 'border-success bg-success/10' : 'border-base-300'"
          :data-signed="d.signed ? 'yes' : 'no'"
        >
          <span class="text-xs uppercase tracking-wide text-base-content/60">
            {{ d.signed ? 'Signed' : current?.document_id === d.document_id ? 'Now' : 'Next' }}
          </span>
          <div class="font-medium">{{ d.title }}</div>
          <router-link
            v-if="d.signed"
            :to="`/signatures/${d.signed.id}`"
            class="link text-sm signed-copy-link"
            >Your signed copy</router-link
          >
        </li>
      </ol>

      <section
        v-if="view.complete"
        class="rounded-xl border border-success bg-success/10 p-6 space-y-2"
        data-testid="sign-complete"
      >
        <h2 class="text-xl font-bold">All signed</h2>
        <p class="text-base-content/80">
          This step is complete. Your signed copies are in your profile whenever you want them.
        </p>
      </section>

      <p v-else-if="!view.documents.length" class="text-base-content/70" data-testid="sign-empty">
        This step has no documents yet. Ask a member of staff.
      </p>

      <article v-else-if="current" class="rounded-xl border border-base-300 bg-base-100">
        <div class="border-b border-base-300 p-5">
          <p class="text-xs text-base-content/60">Version {{ current.version }}</p>
          <h2 class="text-2xl font-bold">{{ current.title }}</h2>
        </div>
        <!-- The server renders this with comrak's defaults, which never pass raw
             HTML through (server/src/visitor_documents.rs; pinned by
             tests/structure/markdown-rendering.spec.ts). -->
        <!-- eslint-disable vue/no-v-html -->
        <div
          class="prose max-w-none max-h-80 overflow-y-auto p-5 bg-base-200/40"
          tabindex="0"
          aria-label="Document text"
          v-html="current.html"
        ></div>
        <!-- eslint-enable vue/no-v-html -->
        <form class="space-y-4 border-t border-base-300 p-5" @submit.prevent="sign">
          <div v-if="view.signature_methods === 'either'" class="join" role="group">
            <button
              type="button"
              class="btn btn-sm join-item method-typed"
              :class="method === 'typed' ? 'btn-active' : ''"
              :aria-pressed="method === 'typed'"
              @click="method = 'typed'"
            >
              Type my name
            </button>
            <button
              type="button"
              class="btn btn-sm join-item method-drawn"
              :class="method === 'drawn' ? 'btn-active' : ''"
              :aria-pressed="method === 'drawn'"
              @click="method = 'drawn'"
            >
              Draw it
            </button>
          </div>

          <label v-if="method === 'typed'" class="form-control">
            <span class="label-text">Your full name</span>
            <input
              v-model="typedName"
              class="input input-bordered typed-name"
              type="text"
              autocomplete="name"
              maxlength="200"
            />
          </label>

          <div v-else class="space-y-2">
            <span class="label-text">Sign with your finger, pen or mouse</span>
            <canvas
              ref="pad"
              width="600"
              height="160"
              class="signature-pad block w-full rounded-lg border border-dashed border-base-300 bg-base-200/40 touch-none"
              role="img"
              aria-label="Signature pad"
              @pointerdown="startStroke"
              @pointermove="moveStroke"
              @pointerup="endStroke"
              @pointerleave="endStroke"
            ></canvas>
            <button type="button" class="btn btn-sm btn-ghost clear-pad" @click="clearPad">
              Clear
            </button>
          </div>

          <label class="flex items-start gap-3 cursor-pointer">
            <input v-model="agreed" type="checkbox" class="checkbox agree" />
            <span>I have read {{ current.title }} in full and agree to it.</span>
          </label>

          <div v-if="signError" role="alert" class="alert alert-error text-sm">
            {{ signError }}
          </div>

          <div class="flex flex-wrap items-center gap-3">
            <button type="submit" class="btn btn-primary sign" :disabled="!canSign || busy">
              Sign {{ current.title }}
            </button>
            <span class="text-xs text-base-content/60">
              Recorded with this version of the document, the time and your device.
            </span>
          </div>
        </form>
      </article>
    </template>
  </div>
</template>

<script setup lang="ts">
// #296: a member signs the documents a signing step asks for, one at a time,
// by typing their name or drawing a signature. What they read is exactly the
// version (and digest) the server served; a document changed meanwhile is
// refused by the server and the page reloads it.
import { computed, onMounted, ref, watch } from 'vue'
import { useRoute } from 'vue-router'
import { memberDocumentsApi } from '@/utils/api'
import { paperColour } from '@/themes/paper'
import type { SigningStepView } from '@/types'

const route = useRoute()
const stepId = computed(() => String(route.params.stepId))

const view = ref<SigningStepView | null>(null)
const loading = ref(true)
const loadError = ref<string | null>(null)
const signError = ref<string | null>(null)
const busy = ref(false)

const method = ref<'typed' | 'drawn'>('typed')
const typedName = ref('')
const agreed = ref(false)
const pad = ref<HTMLCanvasElement | null>(null)
const inked = ref(false)
let drawing = false

/** The first document still to sign. */
const current = computed(() => view.value?.documents.find((d) => !d.signed) ?? null)

const canSign = computed(
  () => agreed.value && (method.value === 'typed' ? typedName.value.trim().length > 1 : inked.value)
)

function show(v: SigningStepView) {
  view.value = v
  if (v.signature_methods === 'drawn') method.value = 'drawn'
  if (v.signature_methods === 'typed') method.value = 'typed'
}

async function load() {
  loading.value = true
  loadError.value = null
  const res = await memberDocumentsApi.step(stepId.value)
  if (res.success && res.data) show(res.data)
  else loadError.value = res.error || 'Could not load the documents'
  loading.value = false
}

// A new document starts unsigned and unticked.
watch(
  () => current.value?.document_id,
  () => {
    agreed.value = false
    clearPad()
  }
)

function context(): CanvasRenderingContext2D | null {
  return pad.value?.getContext('2d') ?? null
}

function point(e: PointerEvent): [number, number] {
  const c = pad.value
  if (!c) return [0, 0]
  const r = c.getBoundingClientRect()
  const sx = r.width ? c.width / r.width : 1
  const sy = r.height ? c.height / r.height : 1
  return [(e.clientX - r.left) * sx, (e.clientY - r.top) * sy]
}

function startStroke(e: PointerEvent) {
  const ctx = context()
  drawing = true
  if (!ctx) return
  const [x, y] = point(e)
  ctx.lineWidth = 2.5
  ctx.lineCap = 'round'
  ctx.strokeStyle = paperColour('--paper-pen')
  ctx.beginPath()
  ctx.moveTo(x, y)
}

function moveStroke(e: PointerEvent) {
  if (!drawing) return
  inked.value = true
  const ctx = context()
  if (!ctx) return
  const [x, y] = point(e)
  ctx.lineTo(x, y)
  ctx.stroke()
}

function endStroke() {
  drawing = false
}

function clearPad() {
  const c = pad.value
  c?.getContext('2d')?.clearRect(0, 0, c.width, c.height)
  inked.value = false
}

async function sign() {
  const doc = current.value
  if (!doc || !canSign.value) return
  busy.value = true
  signError.value = null
  const body =
    method.value === 'typed'
      ? {
          version_id: doc.version_id,
          sha256: doc.sha256,
          method: 'typed' as const,
          typed_name: typedName.value.trim(),
        }
      : {
          version_id: doc.version_id,
          sha256: doc.sha256,
          method: 'drawn' as const,
          drawing: pad.value?.toDataURL('image/png') ?? '',
        }
  const res = await memberDocumentsApi.sign(stepId.value, body)
  if (res.success && res.data) {
    show(res.data)
  } else {
    signError.value = res.error || 'Could not record your signature'
    // What they read may have changed: show what is asked now.
    if (/changed/i.test(signError.value)) await load()
  }
  busy.value = false
}

onMounted(load)
</script>
